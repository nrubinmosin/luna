//! The desktop's services for the window, as plain Rust: the tray, notifications, the single instance, the file
//! pickers, the clipboard, the window's size and place, and the updater
//! (docs/architecture/desktop-services.md). Each is functions and structs
//! taking callbacks, no window type of any toolkit, so that the native window
//! wires one in with a few lines.
//!
//! The native window wires them in (native.rs, native/desktop.rs); the
//! single instance is claimed before it opens (lib.rs `run`).
// The blocking pickers and a few accessors wait for the window's callers.
#![allow(dead_code)]

pub mod clipboard;
pub mod dialog;
pub mod gsync;
pub mod notify;
pub mod registration;
pub mod single;
pub mod tray;
pub mod updater;
pub mod volume;
pub mod window_state;

/// Opens a directory chosen in the window using the platform file manager.
#[cfg(not(windows))]
pub(crate) fn open_directory(dir: &std::path::Path) -> Result<(), String> {
    let program = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    std::process::Command::new(program).arg(dir).spawn().map(|_| ()).map_err(|e| format!("{program}: {e}"))
}

#[cfg(windows)]
fn directory_request(dir: &windows::core::HSTRING) -> windows::Win32::UI::Shell::SHELLEXECUTEINFOW {
    use windows::core::{w, PCWSTR};
    use windows::Win32::UI::{Shell::*, WindowsAndMessaging::SW_SHOW};
    SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: w!("explore"),
        // A shell item path, supplied separately from any command line.
        lpFile: PCWSTR(dir.as_ptr()),
        nShow: SW_SHOW.0,
        ..Default::default()
    }
}

#[cfg(windows)]
pub(crate) fn open_directory(dir: &std::path::Path) -> Result<(), String> {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
    use windows::Win32::UI::Shell::ShellExecuteExW;

    let dir = windows::core::HSTRING::from(dir.as_os_str());
    let mut request = directory_request(&dir);
    // SAFETY: init and uninit are paired on this worker thread. The request
    // and its strings live through the call.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).ok().map_err(|why| format!("Explorer: {why}"))?;
        let opened = ShellExecuteExW(&mut request);
        CoUninitialize();
        opened.map_err(|why| format!("Explorer: {why}"))
    }
}

#[cfg(all(test, windows))]
#[test]
fn pane_folder_explorer_receives_the_comma_as_part_of_a_single_shell_item() {
    let path = r"C:\work\notes,archive";
    let dir = windows::core::HSTRING::from(path);
    let request = directory_request(&dir);
    assert!(request.lpParameters.is_null());
    // SAFETY: the shell item points at the live, NUL-terminated HSTRING.
    assert_eq!(unsafe { request.lpFile.to_string() }.unwrap(), path);
}

/// This build's names (identity.rs): the release's, or the test build's,
/// which runs beside the Luna in use.
fn identity() -> &'static crate::identity::Identity {
    crate::identity::of(env!("LUNA_FLAVOR"))
}

/// The app's identifier, as the installer registers it: the AUMID of the
/// Start-menu shortcut and of every toast, the bundle identifier on macOS,
/// and what the single-instance names are made from.
pub fn identifier() -> &'static str {
    identity().identifier
}

/// What brings the running window up: a second launch (`single`), set by
/// whichever window runs.
static BRING_UP: std::sync::Mutex<Option<std::sync::Arc<dyn Fn() + Send + Sync>>> = std::sync::Mutex::new(None);

/// Sets what `bring_up` does, once the window that does it is there.
pub fn on_bring_up(f: impl Fn() + Send + Sync + 'static) {
    *BRING_UP.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::sync::Arc::new(f));
}

/// Brings the running window up, if one has said how; on the caller's
/// thread, the lock let go first.
pub fn bring_up() {
    let f = BRING_UP.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(f) = f {
        f();
    }
}

/// The name a person sees: the window's title, the tray's tooltip, a
/// notification's sender.
pub fn product_name() -> &'static str {
    identity().product
}

#[cfg(test)]
mod tests {
    /// The value of `!define <name> "<value>"` in an NSIS script.
    fn define<'a>(nsi: &'a str, name: &str) -> &'a str {
        let line = nsi.lines().find(|l| l.starts_with(&format!("!define {name} "))).unwrap_or_else(|| panic!("no {name}"));
        line.split('"').nth(1).unwrap_or_else(|| panic!("{line}"))
    }

    /// The release's names are the ones the installer registers (an
    /// installed Luna's shortcut, toasts and uninstall key were made from
    /// them, and an update finds the install by them), and the test build's
    /// identifier the one its script gives its shortcut, which ties its
    /// toasts to it. Each build goes by its flavor's.
    #[test]
    fn the_names_are_the_ones_the_installer_and_the_test_build_use() {
        use crate::identity::{of, RELEASE, TEST};
        let nsi = include_str!("../../windows/installer.nsi");
        assert_eq!(define(nsi, "BUNDLEID"), RELEASE.identifier);
        assert_eq!(define(nsi, "PRODUCTNAME"), RELEASE.product);
        assert_eq!(define(nsi, "MANUFACTURER"), RELEASE.publisher);
        // Not the name NVIDIA's "Luna" profile holds (desktop/gsync.rs), nor
        // one the core's copy would be taken for (paths.rs `scope`).
        assert_eq!(define(nsi, "MAINBINARYNAME"), "rm-luna");
        assert_eq!(define(nsi, "LOCALDIR"), crate::paths::APP_DIR);
        // Each has a separate purpose under LOCALAPPDATA, including the
        // identifier's folder that the uninstaller removes whole.
        let names = ["DEFAULTINSTALLDIR", "LOCALDIR", "BUNDLEID"].map(|name| define(nsi, name).to_ascii_lowercase());
        assert!(names[0] != names[1] && names[0] != names[2] && names[1] != names[2]);
        let script = include_str!("../../../scripts/test-build.ps1");
        assert!(script.contains(&format!("$appId = '{}'", TEST.identifier)), "test-build.ps1 names another AUMID");
        assert_ne!(TEST.identifier, RELEASE.identifier);
        assert_ne!(TEST.product, RELEASE.product);
        let flavor = of(env!("LUNA_FLAVOR"));
        assert_eq!((super::identifier(), super::product_name()), (flavor.identifier, flavor.product));
    }

    /// The lines of an NSIS script from the one that opens a block (`Section
    /// Install`, `Function .onInstSuccess`) to its end, or none where no such
    /// block is.
    fn block<'a>(nsi: &'a str, opens: &str) -> Vec<&'a str> {
        let mut lines = nsi.lines().skip_while(|l| l.trim_end() != opens);
        let Some(first) = lines.next() else { return Vec::new() };
        let end = if opens.starts_with("Section") { "SectionEnd" } else { "FunctionEnd" };
        std::iter::once(first).chain(lines.take_while(|l| l.trim_end() != end)).collect()
    }

    #[test]
    fn installer_prefers_an_override_then_recovers_the_existing_install() {
        let nsi = include_str!("../../windows/installer.nsi");
        let init = block(nsi, "Function .onInit").join("\n");
        assert!(nsi.contains(r#"InstallDir "${PLACEHOLDER_INSTALL_DIR}""#));
        assert!(init.contains(
            r#"  ${If} $INSTDIR == "${PLACEHOLDER_INSTALL_DIR}"
    Call LunaSelectInstallDir
    StrCpy $LunaAutomaticDir $INSTDIR
  ${EndIf}"#
        ));
        let selection = block(nsi, "Function LunaSelectInstallDir").join("\n");
        let record = selection.find(r#"ReadRegStr $4 SHCTX "${PRODUCTKEY}" """#).unwrap();
        let uninstall = selection.find(r#"ReadRegStr $4 SHCTX "${UNINSTKEY}" "InstallLocation""#).unwrap();
        let previous = selection.find(r#"StrCpy $4 "$LOCALAPPDATA\${PREVIOUSINSTALLDIR}""#).unwrap();
        let default = selection.find(r#"StrCpy $INSTDIR "$LOCALAPPDATA\${DEFAULTINSTALLDIR}""#).unwrap();
        assert!(record < uninstall && uninstall < previous && previous < default);
        // What an uninstall kept, only where no install was found.
        let kept = selection.find("Call LunaHoldsKeptData\n      ${If} $R2 = 1\n        Return").unwrap();
        let recorded = selection[..kept].rfind(r#"ReadRegStr $4 SHCTX "${PRODUCTKEY}" """#).unwrap();
        assert!(previous < recorded && selection[recorded..kept].contains("Call LunaPathProblem\n    ${If} $R9 == \"\"") && kept < default);
        for candidate in [&selection[record..uninstall], &selection[uninstall..previous], &selection[previous..recorded]] {
            assert!(candidate.contains("Call LunaExistingInstallDir\n  ${If} $R2 = 1\n    Return\n  ${EndIf}"));
            assert_eq!(candidate.matches("Return").count(), 1, "failed candidates must fall through");
        }
        assert!(selection[uninstall..previous].contains(
            r#"  ${If} $5 == '"'
  ${AndIf} $6 == '"'
    StrCpy $4 $4 -1 1
  ${EndIf}
  Call LunaExistingInstallDir"#
        ));
        assert_eq!(define(nsi, "PREVIOUSINSTALLDIR"), "rm-luna");
        let existence = block(nsi, "Function LunaExistingInstallDir").join("\n");
        assert!(existence.contains(
            r#"  StrCpy $R2 0
  ${IfThen} $4 == "" ${|} Return ${|}
  StrCpy $INSTDIR $4
  Call LunaPathProblem
  ${If} $R9 == ""
    Call LunaHasAutomaticInstall
  ${EndIf}"#
        ));
        let hooks = include_str!("../../windows/hooks.nsh");
        let path = block(hooks, "Function LunaPathProblem").join("\n");
        assert!(path.contains("GetFullPathNameW"));
        assert!(path.contains("Call LunaLinkOnTheWay"));
        let link = block(hooks, "Function ${UN}LunaLinkOnTheWay").join("\n");
        assert!(link.contains("IntOp $R3 $R2 & 0x400"));
        let files = block(hooks, "Function LunaHasInstallFiles").join("\n");
        assert!(files.contains(r#"StrCpy $R0 "$INSTDIR\${MAINBINARYNAME}.exe""#));
        assert!(files.contains(r#"StrCpy $R1 "$INSTDIR\uninstall.exe""#));
        assert!(files.contains(
            r#"  ${If} $R0 <> -1
  ${AndIf} $R1 <> -1
    IntOp $R0 $R0 | $R1
    IntOp $R0 $R0 & 0x410"#
        ));
    }

    #[test]
    fn installer_automatic_candidates_require_lunas_version_resource() {
        let version = include_str!("../../windows/version.nsh");
        let resource = block(version, "Function LunaExeVersionStrings").join("\n");
        assert!(resource.contains(r#"StrCpy $5 "$INSTDIR\${MAINBINARYNAME}.exe""#));
        assert!(resource.contains(
            "        !insertmacro LunaExeVersionString ProductVersion R0\n        !insertmacro LunaExeVersionString ProductName R1\n        !insertmacro LunaExeVersionString CompanyName R2"
        ));
        let hooks = include_str!("../../windows/hooks.nsh");
        let candidate = block(hooks, "Function LunaHasAutomaticInstall").join("\n");
        assert!(candidate.contains(
            r#"  Call LunaEntryIsThisFolder
  ${If} $R2 = 1
    Call LunaHasMainBinary
  ${Else}
    Call LunaHasInstallFiles
  ${EndIf}
  ${IfThen} $R2 = 0 ${|} Return ${|}
  Push $0
  Push $1
  Push $R0
  Push $R1
  Call LunaExeVersionStrings
  ${If} $R0 == ""
  ${OrIf} $R1 S!= "${PRODUCTNAME}"
  ${OrIf} $R2 S!= "${MANUFACTURER}"
    StrCpy $R2 0
    Goto done
  ${EndIf}"#
        ));
        assert!(candidate.contains("RegOpenKeyExW"));
        assert!(candidate.contains(
            r#"  StrCpy $R2 0
  ${If} $0 = 0
    System::Call 'advapi32::RegCloseKey(p r1)'
    ReadRegStr $1 SHCTX "${UNINSTKEY}" "DisplayVersion"
    ${IfThen} $1 S== $R0 ${|} StrCpy $R2 1 ${|}
  ${ElseIf} $0 = 2 ; ERROR_FILE_NOT_FOUND
    StrCpy $R2 1
  ${EndIf}"#
        ));
    }

    #[test]
    fn installer_only_claims_a_new_or_explicitly_chosen_folder() {
        let nsi = include_str!("../../windows/installer.nsi");
        let install = block(nsi, "Section Install").join("\n");
        assert!(install.contains(
            r#"  Call LunaInstallDirWasChosen
  ${If} $R2 = 0
    ; Only a successful creation here entitles Setup to claim an automatic
    ; destination. Inheritable ACL changes could affect an existing tree.
    System::Call 'kernel32::CreateDirectoryW(w d, p 0) i .R0'
    StrCpy $LunaCreatedInstallDir $R0
  ${EndIf}
  SetOutPath $INSTDIR"#
        ));
        let hooks = include_str!("../../windows/hooks.nsh");
        let claim = block(hooks, "Function LunaClaimInstallDir").join("\n");
        let gate = claim
            .find(
                r#"  Call LunaInstallDirWasChosen
  ; Kept data has been without Luna to watch over its permissions.
  ${IfThen} $R2 = 0 ${|} Call LunaHoldsKeptData ${|}
  ${If} $R2 = 0
    ${If} $LunaCreatedInstallDir <> 1
    ${OrIf} $LunaClaimInside = 1
      Goto done
    ${EndIf}
  ${EndIf}"#,
            )
            .unwrap();
        let acl = claim.find("Call LunaClaimItem").unwrap();
        let done = claim.find("  done:").unwrap();
        assert!(gate < acl && acl < done, "the skip must bypass all ACL and ownership changes");
        let check = block(hooks, "Function LunaCheckInstallDir").join("\n");
        assert!(check.contains("StrCpy $LunaClaimInside $R4"), "what is in the folder is claimed only where something was");
        // One that could not be is no install.
        let failed = claim.find("${If} $LunaClaimFailed <> 0").unwrap();
        assert!(acl < failed && claim[failed..done].contains("!insertmacro LunaRefuse"));
    }

    #[test]
    fn installer_checks_the_folder_before_writes_in_every_mode() {
        let nsi = include_str!("../../windows/installer.nsi");
        let hooks = include_str!("../../windows/hooks.nsh").replace("\r\n", "\n");
        let install = block(nsi, "Section Install").join("\n");
        assert!(install.contains(
            r#"  Call LunaPathProblem
  ${If} $R9 != ""
    !insertmacro LunaRefuse
  ${EndIf}
  Call LunaInstallDirWasChosen"#
        ));
        let hook = install.find("!insertmacro NSIS_HOOK_PREINSTALL").unwrap();
        assert!(!install[..hook].contains("$PassiveMode") && !install[..hook].contains("${Silent}"));
        for operation in ["File ", "WriteUninstaller", "WriteRegStr"] {
            assert!(hook < install.find(operation).unwrap(), "{operation} follows the hook");
        }
        // A folder that will not do is refused with Luna still running; one is
        // made private only when no Luna works in it.
        assert!(hooks.contains("  Call LunaCheckInstallDir\n  Call LunaCheckIfRunning\n  Call LunaClaimInstallDir\n!macroend"));
        assert!(!install.contains("Call LunaCheckIfRunning"));
        let folder_check = block(&hooks, "Function LunaInstallContentsProblem").join("\n");
        let refusal = folder_check.find("already holds files that are not Luna's").unwrap();
        assert!(folder_check[refusal..].contains(
            r#"    Call LunaInstallDirWasChosen
    ${If} $R2 = 0
      Call LunaHasAutomaticInstall
    ${Else}
      Call LunaHasInstallFiles
      ; The user can repair an incomplete install, of which something of
      ; Luna's is there.
      ${If} $R2 = 0
        Call LunaHasDataFile
        ${IfThen} $R2 = 0 ${|} Call LunaHasMainBinary ${|}
        ${IfThen} $R2 = 1 ${|} Call LunaEntryIsThisFolder ${|}
      ${EndIf}
    ${EndIf}
    ${If} $R2 = 0
      Call LunaHoldsKeptData"#
        ));
        assert!(folder_check[refusal..].contains(r#"${IfThen} $R2 = 1 ${|} StrCpy $R9 "" ${|}"#));
        let verify = block(&hooks, "Function .onVerifyInstDir").join("\n");
        assert!(verify.contains(
            r#"  Call LunaPathProblem
  ${If} $R9 == ""
    Call LunaInstallContentsProblem
  ${EndIf}
  ${If} $R9 != ""
    Pop $R9
    Pop $R4
    Abort"#
        ));
        let check = block(&hooks, "Function LunaCheckInstallDir").join("\n");
        assert!(check.contains("Call LunaInstallContentsProblem\n  ${If} $R9 != \"\"\n    !insertmacro LunaRefuse"));
        // Held before it is looked at, until its files are written.
        assert!(check.find("Call LunaHoldInstallDir").unwrap() < check.find("Call LunaPathProblem").unwrap());
        assert!(install.find("WriteUninstaller").unwrap() < install.find("Call LunaLetGoInstallDir").unwrap());
        assert!(hooks.contains("MessageBox MB_ICONSTOP|MB_OK \"$R9\" /SD IDOK\n  DetailPrint \"$R9\"\n  Call LunaTellCaller\n  SetErrorLevel 2\n  Abort \"$R9\""));
    }

    #[test]
    fn installer_uninstall_keeps_the_fresh_default_out_of_fallback_cleanup() {
        let nsi = include_str!("../../windows/installer.nsi");
        let hooks = include_str!("../../windows/hooks.nsh").replace("\r\n", "\n");
        // The default only chooses the setup destination. The uninstaller
        // works from its own folder and the separate data fallback.
        assert_eq!(nsi.matches("${DEFAULTINSTALLDIR}").count(), 1);
        assert!(!hooks.contains("${DEFAULTINSTALLDIR}"));
        let flat = hooks.lines().map(str::trim).collect::<Vec<_>>().join("\n");
        for name in ["core", "webview"] {
            let gated = format!("${{If}} $LunaLocalWasOurs = 1\nStrCpy $R0 \"{name}\"\nCall un.LunaRemoveShared");
            assert!(flat.contains(&gated), "{name}");
        }
        let shared = block(&hooks, "Function un.LunaRemoveShared").join("\n");
        let asked = shared.find("Call un.LunaFindData").expect("whose it is, asked again");
        let proven = shared.find("${If} $LunaLocalData = 1\n  ${AndIf} $LunaLocalOurs = 1").unwrap();
        assert!(asked < proven && proven < shared.find("!insertmacro LunaRemove").unwrap());
    }

    /// What several copies of Luna share goes only with the copy it names;
    /// scripts/installer-cases.ps1 runs each case. Every folder deleted whole
    /// goes through the check for links, and a shared data folder not shown
    /// to be this copy's has no core stopped and no profile undone.
    #[test]
    fn the_uninstaller_takes_only_what_is_shown_to_be_its_own() {
        let nsi = include_str!("../../windows/installer.nsi").replace("\r\n", "\n");
        let hooks = include_str!("../../windows/hooks.nsh").replace("\r\n", "\n");
        let uninstall = block(&nsi, "Section Uninstall").join("\n");
        for owned in [
            "${If} $LunaEntryIsOurs = 1\n      !insertmacro DeleteAppUserModelId",
            "${If} $LunaEntryIsOurs = 1\n    DeleteRegKey HKCU \"${UNINSTKEY}\"",
            "${AndIf} $LunaRunOnceIsOurs = 1\n    DeleteRegValue",
            "${If} $LunaRecordIsOurs = 1\n          DeleteRegValue SHCTX \"${PRODUCTKEY}\" \"\"",
        ] {
            assert!(uninstall.contains(owned), "{owned}");
        }
        // While data stays, so does what the setup finds it again by.
        let stays = uninstall.find("Call un.LunaDataStays\n    ${If} $R2 = 1\n      WriteRegStr").unwrap();
        assert!(stays < uninstall.find("$LunaRecordIsOurs").unwrap());
        // Whose each is, asked after the last wait.
        assert!(uninstall.find("Call un.LunaNvidiaUndo").unwrap() < uninstall.find("Call un.LunaReadWhatIsOurs").unwrap());
        // NSIS's own deletes and icacls go by path, through a junction inside:
        // only a shortcut goes so.
        let items = include_str!("../../windows/items.nsh");
        for line in nsi.lines().chain(hooks.lines()).chain(items.lines()).map(str::trim_start) {
            assert!(!line.starts_with("RMDir ") && !line.contains("icacls.exe"), "{line}");
            assert!(!line.starts_with("Delete ") || line.contains(".lnk\""), "{line}");
        }
        // Nor is a file made to see whether one can be: its name may be
        // somebody's link to a file elsewhere.
        for line in hooks.lines().map(str::trim_start).filter(|line| line.starts_with("FileOpen ")) {
            assert!(line.ends_with(" r"), "{line}");
        }
        // Not with rights the account's other programs lack, and not in a
        // folder nothing could be deleted from: both before the first step.
        let init = block(&nsi, "Function un.onInit").join("\n");
        let refused = init.find("Call un.LunaTokenRights\n  Pop $0\n  StrCpy $R9 \"\"\n  ${If} $0 = 2").unwrap();
        let named = init.find("Call un.LunaEntryIsThisFolder\n    ${If} $R2 = 0").expect("an account with no other rights: its own alone");
        assert!(refused < named && named < init.find("Call un.LunaCheckInstallDir").unwrap());
        let before = &hooks[hooks.find("!macro NSIS_HOOK_PREUNINSTALL").unwrap()..];
        let unproven = before.find("${If} $LunaLocalData = 1\n  ${AndIf} $LunaLocalOurs <> 1").unwrap();
        let otherwise = unproven + before[unproven..].find("\n  ${Else}\n").unwrap();
        assert!(otherwise < before.find("--stop-core'").unwrap());
        let undo = &hooks[hooks.find("Function un.LunaNvidiaUndo").unwrap()..];
        assert!(undo.find("${AndIf} $LunaLocalOurs <> 1\n    Return").unwrap() < undo.find("--nvidia-undo'").unwrap());
        // The switch the cases run a silent uninstall with is in no release.
        assert!(nsi.contains("!ifdef LUNA_CASES\n    ${GetOptions} $CMDLINE \"/DELETEDATA\""));
        // Nor does what they build, a stand-in under Luna's names, run elsewhere.
        for opens in ["Function .onInit", "Function un.onInit"] {
            let init = block(&nsi, opens);
            assert!(init[3].trim() == "!ifdef LUNA_CASES" && init[4].contains("GITHUB_ACTIONS"), "{init:?}");
        }
        assert!(!include_str!("../../../scripts/build-windows.ps1").contains("LUNA_CASES"));
    }

    /// The setup starts Luna again after an update (`/R`) from the end of
    /// its install section, never from .onInstSuccess: with the window an
    /// update's `/P` gives it, that callback runs inside a message the
    /// install thread sends the window, where COM refuses the call to the
    /// shell (RPC_E_CANTCALLOUT_ININPUTSYNCCALL, seen in the 0.19 to 0.20
    /// rehearsal), and Luna was started as the setup's child instead, in the
    /// updating Luna's environment.
    #[test]
    fn the_restart_after_an_update_is_asked_of_the_shell_from_the_install_section() {
        let nsi = include_str!("../../windows/installer.nsi");
        let calls = |lines: &[&str]| lines.iter().filter(|l| l.trim() == "Call LunaRunAsUser").count();
        let install = block(nsi, "Section Install");
        assert!(!install.is_empty(), "installer.nsi has no Section Install");
        assert_eq!(calls(&install), 1, "the install section starts Luna again once");
        let restart = install.iter().position(|l| l.contains(r#"${GetOptions} $CmdHead "/R""#)).expect("the install section reads /R");
        assert!(install[restart..].iter().any(|l| l.trim() == "Call LunaRunAsUser"), "the restart follows the /R check");
        assert_eq!(calls(&block(nsi, "Function .onInstSuccess")), 0, ".onInstSuccess may not ask the shell");
    }

    /// The setup's refusals (a 0.20 Luna still installed; an update with no
    /// install of this Luna's names to update) are made in .onInit, which
    /// runs before any section: nothing written, no folder made, no setup's
    /// mutex taken before them.
    #[test]
    fn the_refusals_come_before_anything_is_changed() {
        let nsi = include_str!("../../windows/installer.nsi");
        let init = block(nsi, "Function .onInit");
        assert!(!init.is_empty(), "installer.nsi has no .onInit");
        let refusal = init.iter().position(|l| l.trim() == "!insertmacro LunaRefuse").expect("the refusal is in .onInit");
        for (what, needle) in
            [("the 0.20 record", "${FORMERUNINSTKEY}"), ("the update's record", "${UNINSTKEY}"), ("the exe", "${MAINBINARYNAME}.exe")]
        {
            assert!(init[..refusal].iter().any(|l| l.contains(needle)), "{what} is checked before the refusal");
        }
        let changes = [
            "SetOutPath",
            "Write",
            "Delete",
            "RMDir",
            "CreateDirectory",
            "CopyFiles",
            "Rename",
            "Exec",
            "CreateMutex",
            "Call LunaOneSetupAtATime",
        ];
        for line in &init {
            assert!(!changes.iter().any(|c| line.trim_start().starts_with(c)), ".onInit changes something: {line}");
        }
    }

    #[test]
    fn setup_refuses_elevation_before_installing() {
        let init = block(include_str!("../../windows/installer.nsi"), "Function .onInit");
        let at = init.iter().position(|line| line.trim() == "Call LunaElevation").expect("setup checks its own token");
        assert_eq!(init[at - 1].trim(), r#"Push """#);
        assert_eq!(init[at + 1].trim(), "Pop $0");
        assert_eq!(init[at + 2].trim(), r#"${If} $0 != "0""#);
        assert_eq!(init[at + 4].trim(), "!insertmacro LunaRefuse");
    }

    /// The updating Luna stopped its sessions before it ran the setup, so
    /// every refusal of an update starts Luna again, or says to: the shell is
    /// asked as after an update that went through, for an exe that reads as
    /// Luna's alone.
    #[test]
    fn an_update_that_is_refused_starts_luna_again() {
        let hooks = include_str!("../../windows/hooks.nsh").replace("\r\n", "\n");
        assert!(hooks.contains("!macro LunaRefuse\n  Call LunaStartAgain\n"));
        let nsi = include_str!("../../windows/installer.nsi");
        // NSIS's own way out too, once in all, and never beside a Luna that
        // was not closed.
        let failed = block(nsi, "Function .onInstFailed").join("\n");
        let unless =
            failed.find("${If} $UpdateMode <> 1\n  ${OrIf} $LunaStartTried = 1\n  ${OrIf} $LunaAppClosed <> 1\n    Return").unwrap();
        assert!(unless < failed.find("Call LunaStartAgain").unwrap());
        let again = block(nsi, "Function LunaStartAgain").join("\n");
        assert!(again.contains("StrCpy $LunaStartTried 1"));
        let at = |what: &str| again.find(what).unwrap_or_else(|| panic!("no {what}"));
        assert!(at("${IfThen} $UpdateMode <> 1 ${|} Return ${|}") < at("Call LunaHasMainBinary"));
        assert!(at("Call LunaHasMainBinary") < at("Call LunaExeVersionStrings"));
        assert!(at("Call LunaExeVersionStrings") < at("Call LunaRunAsUser"));
        assert!(at("Call LunaRunAsUser") < at("Start Luna again to get your sessions back"));
    }

    /// A partial install is never taken for a whole one: NSIS only raises its error
    /// flag for a file it could not write or a registry value it could not
    /// set, so the install section clears the flag before Luna's files and
    /// before the install's record, and stops (`LunaRefuse`) where it is
    /// raised after either, before the restart.
    #[test]
    fn a_partial_install_stops_before_the_restart() {
        let nsi = include_str!("../../windows/installer.nsi");
        let install = block(nsi, "Section Install");
        let at = |what: &str| install.iter().position(|l| l.contains(what)).unwrap_or_else(|| panic!("the install section has no {what}"));
        let all = |what: &str| install.iter().enumerate().filter(|(_, l)| l.trim() == what).map(|(i, _)| i).collect::<Vec<_>>();
        let (clears, checks, refusals) = (all("ClearErrors"), all("${If} ${Errors}"), all("!insertmacro LunaRefuse"));
        let checked_between =
            |from: usize, to: usize| checks.iter().any(|&c| from < c && c < to && refusals.iter().any(|&r| c < r && r < c + 4));
        let exe = at(r#"File "/oname=${MAINBINARYNAME}.exe""#);
        let (uninstaller, read, record) =
            (at("WriteUninstaller"), at(r#"ReadRegStr $R0 SHCTX "${PRODUCTKEY}""#), at(r#"WriteRegStr SHCTX "${PRODUCTKEY}" """#));
        let (last_value, restart) = (at(r#""NoRepair""#), at("Call LunaRunAsUser"));
        assert!(clears.iter().any(|&c| c < exe), "the flag is cleared before Luna's files");
        assert!(checked_between(uninstaller, read), "a file not written stops the setup");
        assert!(clears.iter().any(|&c| read < c && c < record), "the flag the record's reads raise is cleared before its writes");
        assert!(checked_between(last_value, restart), "a record not written stops the setup before the restart");
    }
}
