; installer.nsi uses these hooks at the same points as the Tauri installer
; shipped with Luna 0.19.

; The install folder is also Luna's data folder wherever it is writable: the
; sessions' history (agents.jsonl), the log, settings, attachments, the
; WebView's profile. Left to inherit, it takes the ACL of the folder it is in,
; which on a second drive commonly lets every signed-in user read all of that,
; replace the exe or plant a DLL beside it. Setup makes a new or explicitly
; chosen folder private before writing files. It resets existing contents
; only in a chosen folder. An automatic update uses the permissions already
; in place. Luna checks its data as its core starts (paths.rs `protect_data_dir`).
!macro NSIS_HOOK_PREINSTALL
  Call LunaClaimInstallDir
!macroend

; A define or variable that does not resolve in Luna's own steps fails the
; build (warning 6000, "unknown variable/constant"), rather than leave the
; text as it is: that once made the existence check below never match.
!pragma warning push
!pragma warning error 6000

; Stops the installation with `$R9` said.
!macro LunaRefuse
  MessageBox MB_ICONSTOP|MB_OK "$R9" /SD IDOK
  DetailPrint "$R9"
  SetErrorLevel 2
  Abort "$R9"
!macroend

; icacls with these arguments on the install folder; a failure stops the
; installation, its exit code said.
!macro LunaIcacls ARGS
  nsExec::ExecToLog '"$SYSDIR\icacls.exe" ${ARGS}'
  Pop $R8
  ${If} $R8 != 0
    StrCpy $R9 "Could not make $INSTDIR private to you (icacls exit code $R8). Luna was not installed."
    !insertmacro LunaRefuse
  ${EndIf}
!macroend

; What makes $INSTDIR no place for Luna as a path, in $R9 (empty when
; nothing does): a drive's root, whose ACL is the whole drive's, or a link or
; junction at the folder or on the way to it, through which a DACL set there
; would land wherever it points.
Function LunaPathProblem
  Push $R0
  Push $R1
  Push $R2
  Push $R3
  StrCpy $R9 ""
  System::Call 'kernel32::GetFullPathNameW(w d, i ${NSIS_MAX_STRLEN}, w .R1, p 0) i .R0'
  ${If} $R0 = 0
  ${OrIf} $R0 >= ${NSIS_MAX_STRLEN}
    StrCpy $R9 "$INSTDIR is not a usable path. Choose a folder of its own for Luna."
    Goto done
  ${EndIf}
  ; Inspect the directory itself even if the spelling ends in a separator.
  StrCpy $R0 $R1 1 -1
  ${IfThen} $R0 == "\" ${|} StrCpy $R1 $R1 -1 ${|}
  StrLen $R0 "$R1"
  ${GetParent} "$R1" $R2
  ${If} $R0 <= 3
  ${OrIf} $R2 == ""
    StrCpy $R9 "$INSTDIR is the root of a drive. Choose a folder of its own for Luna."
  ${EndIf}
  ${Do}
    ${IfThen} $R9 != "" ${|} ${ExitDo} ${|}
    StrLen $R0 "$R1"
    ${IfThen} $R0 <= 2 ${|} ${ExitDo} ${|}
    System::Call 'kernel32::GetFileAttributesW(w R1) i .R2'
    ${If} $R2 <> -1
      IntOp $R3 $R2 & 0x400 ; FILE_ATTRIBUTE_REPARSE_POINT
      ${If} $R3 <> 0
        StrCpy $R9 "$R1 is a link or junction. Choose a folder that is not reached through one."
      ${EndIf}
    ${EndIf}
    ${GetParent} "$R1" $R1
  ${LoopUntil} $R1 == ""
  done:
  Pop $R3
  Pop $R2
  Pop $R1
  Pop $R0
FunctionEnd

; Whether both of Luna's installed executables are plain files, in $R2.
Function LunaHasInstallFiles
  Push $R0
  Push $R1
  StrCpy $R2 0
  StrCpy $R0 "$INSTDIR\${MAINBINARYNAME}.exe"
  StrCpy $R1 "$INSTDIR\uninstall.exe"
  System::Call 'kernel32::GetFileAttributesW(w R0) i .R0'
  System::Call 'kernel32::GetFileAttributesW(w R1) i .R1'
  ${If} $R0 <> -1
  ${AndIf} $R1 <> -1
    IntOp $R0 $R0 | $R1
    IntOp $R0 $R0 & 0x410 ; FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY
    ${IfThen} $R0 = 0 ${|} StrCpy $R2 1 ${|}
  ${EndIf}
  Pop $R1
  Pop $R0
FunctionEnd

; Whether the already checked path holds the installed executables with
; Luna's version resource, in $R2. An existing uninstall record must agree
; with the executable's full version, including any pre-release suffix.
Function LunaHasAutomaticInstall
  Call LunaHasInstallFiles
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
  ${EndIf}

  ; Distinguish a missing key from an existing key with no usable version.
  ; HKCU, KEY_QUERY_VALUE, in the same registry view SetContext chose.
  StrCpy $0 0x1
  ${IfThen} ${RunningX64} ${|} IntOp $0 $0 | 0x100 ${|}
  System::Call 'advapi32::RegOpenKeyExW(p 0x80000001, w "${UNINSTKEY}", i 0, i r0, *p .r1) i .r0'
  StrCpy $R2 0
  ${If} $0 = 0
    System::Call 'advapi32::RegCloseKey(p r1)'
    ReadRegStr $1 SHCTX "${UNINSTKEY}" "DisplayVersion"
    ${IfThen} $1 S== $R0 ${|} StrCpy $R2 1 ${|}
  ${ElseIf} $0 = 2 ; ERROR_FILE_NOT_FOUND
    StrCpy $R2 1
  ${EndIf}
  done:
  Pop $R1
  Pop $R0
  Pop $1
  Pop $0
FunctionEnd

; Whether the folder was supplied by /D= or changed on the directory page,
; in $R2. Compare full paths so spelling alone cannot turn the default
; into a choice.
Function LunaInstallDirWasChosen
  StrCpy $R2 1
  ${IfThen} $LunaAutomaticDir == "" ${|} Return ${|}
  StrCpy $R2 0
  ${If} ${Silent}
  ${OrIf} $PassiveMode = 1
    Return
  ${EndIf}
  Push $R0
  Push $R1
  StrCpy $R0 "$INSTDIR\."
  System::Call 'kernel32::GetFullPathNameW(w R0, i ${NSIS_MAX_STRLEN}, w .R0, p 0) i .R2'
  ${If} $R2 > 0
  ${AndIf} $R2 < ${NSIS_MAX_STRLEN}
    StrCpy $R1 "$LunaAutomaticDir\."
    System::Call 'kernel32::GetFullPathNameW(w R1, i ${NSIS_MAX_STRLEN}, w .R1, p 0) i .R2'
    ${If} $R2 > 0
    ${AndIf} $R2 < ${NSIS_MAX_STRLEN}
    ${AndIf} $R0 != $R1
      StrCpy $R2 1
      Goto done
    ${EndIf}
  ${EndIf}
  StrCpy $R2 0
  done:
  Pop $R1
  Pop $R0
FunctionEnd

; Check the contents of a folder whose path has already been checked.
; $R9 gives the problem, if any, and $R4 tells the claim whether existing
; files need their ACLs reset.
Function LunaInstallContentsProblem
  Push $R0
  Push $R1
  Push $R2
  Push $R5
  Push $R6

  ; Empty, or Luna already: a folder holding anything else is someone's, and
  ; making it private would take it away from them.
  StrCpy $R4 0
  FindFirst $R5 $R6 "$INSTDIR\*"
  ${DoWhile} $R6 != ""
    ${If} $R6 != "."
    ${AndIf} $R6 != ".."
      StrCpy $R4 1
    ${EndIf}
    FindNext $R5 $R6
  ${Loop}
  FindClose $R5
  ${If} $R4 = 1
    StrCpy $R9 "$INSTDIR already holds files that are not Luna's. Choose an empty folder for Luna."
    Call LunaInstallDirWasChosen
    ${If} $R2 = 0
      Call LunaHasAutomaticInstall
      ${IfThen} $R2 = 1 ${|} StrCpy $R9 "" ${|}
      Goto done
    ${EndIf}
    Call LunaHasInstallFiles
    ${If} $R2 = 1
      StrCpy $R9 ""
    ${Else}
      ; The user can repair an incomplete install of this version.
      ReadRegStr $R0 SHCTX "${UNINSTKEY}" "InstallLocation"
      ReadRegStr $R1 SHCTX "${UNINSTKEY}" "DisplayVersion"
      ${If} $R0 == "$\"$INSTDIR$\""
      ${AndIf} $R1 == "${VERSION}"
        StrCpy $R9 ""
      ${EndIf}
    ${EndIf}
  ${EndIf}
  done:
  Pop $R6
  Pop $R5
  Pop $R2
  Pop $R1
  Pop $R0
FunctionEnd

; Keep Install disabled until the directory page holds a usable folder.
; Passive and silent installs skip the page; the hook still checks them.
Function .onVerifyInstDir
  Push $R4
  Push $R9
  Call LunaPathProblem
  ${If} $R9 == ""
    Call LunaInstallContentsProblem
  ${EndIf}
  ${If} $R9 != ""
    Pop $R9
    Pop $R4
    Abort
  ${EndIf}
  Pop $R9
  Pop $R4
FunctionEnd

Function LunaClaimInstallDir
  ; The steps after this hook keep their registers.
  Push $R0
  Push $R1
  Push $R2
  Push $R3
  Push $R4
  Push $R7
  Push $R8
  Push $R9
  Call LunaPathProblem
  ${If} $R9 != ""
    !insertmacro LunaRefuse
  ${EndIf}
  Call LunaInstallContentsProblem
  ${If} $R9 != ""
    ${If} ${Silent}
      ; Silent mode has no dialog or visible details.
      System::Call 'kernel32::AttachConsole(i -1) i .R0'
      ${If} $R0 <> 0
        System::Call 'kernel32::GetStdHandle(i -11) p .R0'
        FileWrite $R0 "$R9$\n"
      ${EndIf}
    ${EndIf}
    !insertmacro LunaRefuse
  ${EndIf}

  Call LunaInstallDirWasChosen
  ${If} $R2 = 0
    ${If} $LunaCreatedInstallDir <> 1
    ${OrIf} $R4 = 1
      Goto done
    ${EndIf}
  ${EndIf}

  ; The installing user's SID, from `"machine\name","S-1-5-…"`: a name holds
  ; no quote, so the SID is what follows the last `","`.
  nsExec::ExecToStack '"$SYSDIR\whoami.exe" /user /fo csv /nh'
  Pop $R0
  Pop $R1
  StrCpy $R7 ""
  ${If} $R0 == 0
    StrCpy $R2 0
    ${Do}
      StrCpy $R3 $R1 4 $R2
      ${IfThen} $R3 == "" ${|} ${ExitDo} ${|}
      ${If} $R3 == '","S'
        IntOp $R2 $R2 + 3
        ${Do}
          StrCpy $R3 $R1 1 $R2
          ${IfThen} $R3 == '"' ${|} ${ExitDo} ${|}
          ${IfThen} $R3 == "" ${|} ${ExitDo} ${|}
          StrCpy $R7 "$R7$R3"
          IntOp $R2 $R2 + 1
        ${Loop}
        ${ExitDo}
      ${EndIf}
      IntOp $R2 $R2 + 1
    ${Loop}
  ${EndIf}
  StrCpy $R3 $R7 4
  ${If} $R3 != "S-1-"
    StrCpy $R9 "Could not tell which user is installing (whoami exit code $R0). Luna was not installed."
    !insertmacro LunaRefuse
  ${EndIf}

  ; Luna's note that a pass made its folder private (paths.rs
  ; `verified_marker`) is never taken from a folder that was open: the next
  ; start makes and verifies its own.
  Delete "$INSTDIR\core\private-verified"

  ; Its own explicit entries go, then what it inherits, and these three are
  ; all it has; the folder is the installing user's too, so no one else keeps
  ; an owner's say over it. /L: a link inside is changed itself, never what it
  ; points at.
  !insertmacro LunaIcacls '"$INSTDIR" /reset /L /Q'
  !insertmacro LunaIcacls '"$INSTDIR" /inheritance:r /grant:r "*$R7:(OI)(CI)F" "*S-1-5-18:(OI)(CI)F" "*S-1-5-32-544:(OI)(CI)F" /L /Q'
  !insertmacro LunaIcacls '"$INSTDIR" /setowner "*$R7" /L /Q'
  ${If} $R4 = 1
    !insertmacro LunaIcacls '"$INSTDIR\*" /reset /T /C /L /Q'
    ; And everything in it this user's too: an owner may rewrite the DACL of
    ; what is theirs, whatever the folder says.
    !insertmacro LunaIcacls '"$INSTDIR\*" /setowner "*$R7" /T /C /L /Q'
  ${EndIf}
  done:
  Pop $R9
  Pop $R8
  Pop $R7
  Pop $R4
  Pop $R3
  Pop $R2
  Pop $R1
  Pop $R0
FunctionEnd
!pragma warning pop

; Whether this install's data is in %LOCALAPPDATA%\rm-luna rather than in
; the install folder, $LunaLocalData 1: as Luna decides it (paths.rs
; `data_dir`), by whether the install folder takes a file. Else that
; folder is another Luna's (an install there, a portable copy's), and is
; left alone.
Var LunaLocalData
Function un.LunaDataIsLocal
  Push $0
  Push $1
  StrCpy $LunaLocalData 1
  ; Named for this run, as Luna's own probe is for its process: a file left
  ; by an earlier one, read-only say, cannot decide this one.
  System::Call 'kernel32::GetCurrentProcessId() i .r1'
  ClearErrors
  FileOpen $0 "$INSTDIR\.luna-write-probe-$1" w
  ${IfNot} ${Errors}
    FileClose $0
    StrCpy $LunaLocalData 0
    ; Decided already: a probe that will not go only stays behind.
    Delete "$INSTDIR\.luna-write-probe-$1"
    ClearErrors
  ${EndIf}
  Pop $1
  Pop $0
FunctionEnd

; `luna --hooks-left`'s exit code where hooks of Luna's Library are still in
; the accounts (src/library/hooks/mod.rs).
!define LUNA_HOOKS_LEFT 3

; The accounts' CLIs run the Library's hooks by themselves, from the data
; folder, which stays: with Luna gone nothing takes them out. Said before
; anything is closed or removed, with a way back. An update keeps them, and
; a silent or passive uninstall has no one to ask: there the log says it.
Function un.LunaHooksLeft
  ${If} $UpdateMode = 1
    Return
  ${EndIf}
  Push $0
  Push $1
  nsExec::Exec '"$INSTDIR\${MAINBINARYNAME}.exe" --hooks-left'
  Pop $0
  ${If} $0 == ${LUNA_HOOKS_LEFT}
    Call un.LunaDataIsLocal
    StrCpy $1 "$INSTDIR\library-hooks"
    ${If} $LunaLocalData = 1
      StrCpy $1 "$LOCALAPPDATA\${LOCALDIR}\library-hooks"
    ${EndIf}
    StrCpy $1 "Hooks from Luna's Library stay in your accounts and keep running. To stop them, cancel and take them out of your accounts in Library first. If you delete $1 later, they fail."
    DetailPrint "$1"
    ${IfNot} ${Silent}
    ${AndIf} $PassiveMode <> 1
      MessageBox MB_ICONEXCLAMATION|MB_OKCANCEL|MB_DEFBUTTON2 "$1" IDOK goes_on
        Abort "Canceled. Nothing was removed."
      goes_on:
    ${EndIf}
  ${ElseIf} $0 != 0
    DetailPrint "Could not tell whether hooks from Luna's Library are still in your accounts (luna --hooks-left: $0)."
  ${EndIf}
  Pop $1
  Pop $0
FunctionEnd

; Whether the uninstaller knows Luna's window closed (LunaCheckIfRunning, in
; installer.nsi) and its core stopped (NSIS_HOOK_PREUNINSTALL): 1 only then.
; The NVIDIA undo waits for both.
Var LunaAppClosed
Var LunaCoreStopped

!macro NSIS_HOOK_PREUNINSTALL
  Call un.LunaDataIsLocal
  ; The sessions run in Luna's core, a process started from a copy of the exe
  ; under the data folder. Left running, it would keep its sessions going with
  ; no Luna to reach them, and hold files the uninstaller has to remove. Asked
  ; to stop, it has each session quit first; this waits until it is gone.
  StrCpy $LunaCoreStopped 0
  nsExec::Exec '"$INSTDIR\${MAINBINARYNAME}.exe" --stop-core'
  Pop $0
  ; The copies of the exe the core ran from are program, not data: they go
  ; with it. They sit in the data folder, which is the install folder when
  ; that is writable and %LOCALAPPDATA%\rm-luna otherwise. Only once no core
  ; runs (exit 0): one still running (held for an update under way, which
  ; stops only for the window that asked for it) keeps its folder, whose
  ; core.json is how a window finds it and whose lock keeps a second core
  ; from starting beside it. A job keeper can still hold an executable
  ; copy open. Ask Windows to delete any locked copies and folders at reboot.
  ${If} $0 == 0
    StrCpy $LunaCoreStopped 1
    RMDir /r /REBOOTOK "$INSTDIR\core"
    ${If} $LunaLocalData = 1
      RMDir /r /REBOOTOK "$LOCALAPPDATA\${LOCALDIR}\core"
    ${EndIf}
  ${Else}
    DetailPrint "A Luna core is still running (luna --stop-core: $0); its folder is left in place."
  ${EndIf}
!macroend

; The profile Luna made in NVIDIA's driver profiles for its exe, G-SYNC off
; (src/desktop/gsync.rs), removed, or only Luna's entries in it where someone
; added their own. Run only once the window is known closed and the core
; stopped (un.LunaCheckIfRunning, NSIS_HOOK_PREUNINSTALL), so that neither
; writes the record or the profile meanwhile (the exe's lock keeps a window
; started since from it); else skipped, and said. Not on an update, whose
; Luna keeps it. Where it is not done (the driver asks for administrator
; rights, exit 2; the record is refused or another Luna holds it, 3; anything
; else), the exe's one line says why. What is skipped or not done is said in
; the log and, unless silent or passive, in a message.
Function un.LunaNvidiaUndo
  ${If} $UpdateMode = 1
    Return
  ${EndIf}
  Push $0
  Push $1
  StrCpy $0 0
  ${If} $LunaCoreStopped <> 1
    StrCpy $0 "skipped"
    StrCpy $1 "Luna's G-SYNC profile in NVIDIA's settings is left in place: a Luna core is still running."
  ${ElseIf} $LunaAppClosed <> 1
    StrCpy $0 "skipped"
    StrCpy $1 "Luna's G-SYNC profile in NVIDIA's settings is left in place: whether Luna's window is closed could not be told."
  ${Else}
    nsExec::ExecToStack '"$INSTDIR\${MAINBINARYNAME}.exe" --nvidia-undo'
    Pop $0
    Pop $1
    ${If} $1 == ""
      StrCpy $1 "Luna's G-SYNC profile in NVIDIA's settings may be left in place (luna --nvidia-undo: $0)."
    ${EndIf}
  ${EndIf}
  ${If} $0 != 0
    DetailPrint "$1"
    ${IfNot} ${Silent}
    ${AndIf} $PassiveMode <> 1
      MessageBox MB_ICONINFORMATION|MB_OK "$1"
    ${EndIf}
  ${EndIf}
  Pop $1
  Pop $0
FunctionEnd

!macro NSIS_HOOK_POSTUNINSTALL
  ; "Delete the application data" clears what Tauri keeps under the app's
  ; identifier; the WebView's profile — chats, layout — is in the data folder
  ; instead, so it goes here. Not on an update, which uninstalls first.
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    RMDir /r "$INSTDIR\webview"
    ${If} $LunaLocalData = 1
      RMDir /r "$LOCALAPPDATA\${LOCALDIR}\webview"
    ${EndIf}
  ${EndIf}
!macroend
