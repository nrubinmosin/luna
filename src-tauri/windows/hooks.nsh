; installer.nsi uses these hooks at the same points as the Tauri installer
; shipped with Luna 0.19.

; The install folder is also Luna's data folder wherever it is writable: the
; sessions' history (agents.jsonl), the log, settings, attachments, the
; WebView's profile. Left to inherit, it takes the ACL of the folder it is in,
; which on a second drive commonly lets every signed-in user read all of that,
; replace the exe or plant a DLL beside it. Setup makes a new or explicitly
; chosen folder private before writing files. It resets existing contents
; only in a chosen folder or in data an uninstall kept. An automatic update uses the permissions already
; in place. Luna checks its data as its core starts (paths.rs `protect_data_dir`).
; Whether the folder will do comes before a running Luna is closed, its
; permissions after: a Luna at work makes and deletes files meanwhile.
!macro NSIS_HOOK_PREINSTALL
  Call LunaCheckInstallDir
  Call LunaCheckIfRunning
  Call LunaClaimInstallDir
!macroend

; A define or variable that does not resolve in Luna's own steps fails the
; build (warning 6000, "unknown variable/constant"), rather than leave the
; text as it is: that once made the existence check below never match.
!pragma warning push
!pragma warning error 6000

; Stops the installation with `$R9` said, and Luna started again where this was
; its update.
!macro LunaRefuse
  Call LunaStartAgain
  MessageBox MB_ICONSTOP|MB_OK "$R9" /SD IDOK
  DetailPrint "$R9"
  Call LunaTellCaller
  SetErrorLevel 2
  Abort "$R9"
!macroend

; What the setup and the uninstaller both ask of a folder: whose it is, and
; whether a link leads to it.
!macro LunaFolderFunctions UN
; Says $R9 to the caller of a silent run, which has no dialog and no details to
; see: in its console, or where it sent the output.
Function ${UN}LunaTellCaller
  ${If} ${Silent}
    Push $0
    System::Call 'kernel32::AttachConsole(i -1) i .r0'
    System::Call 'kernel32::GetStdHandle(i -11) p .r0'
    FileWrite $0 "$R9$\n"
    ClearErrors
    Pop $0
  ${EndIf}
FunctionEnd

; The path $R0 in full and in long names, no separator at its end; "" when it
; is no usable path. One that is not there keeps the names it has.
Function ${UN}LunaFullPath
  Push $0
  Push $1
  ${If} $R0 != ""
    System::Call 'kernel32::GetFullPathNameW(w R0, i ${NSIS_MAX_STRLEN}, w .r1, p 0) i .r0'
    ${If} $0 = 0
    ${OrIf} $0 >= ${NSIS_MAX_STRLEN}
      StrCpy $R0 ""
    ${Else}
      StrCpy $R0 $1
      System::Call 'kernel32::GetLongPathNameW(w R0, w .r1, i ${NSIS_MAX_STRLEN}) i .r0'
      ${If} $0 > 0
      ${AndIf} $0 < ${NSIS_MAX_STRLEN}
        StrCpy $R0 $1
      ${EndIf}
      StrCpy $1 $R0 1 -1
      ${IfThen} $1 == "\" ${|} StrCpy $R0 $R0 -1 ${|}
    ${EndIf}
  ${EndIf}
  Pop $1
  Pop $0
FunctionEnd

; Where the path $R0 leads, through any link, as Windows names it; "" when that
; cannot be told.
Function ${UN}LunaRealPath
  Push $R1
  StrCpy $LunaItemForm 0
  System::Call 'kernel32::CreateFileW(w R0, i 0x80, i 7, p 0, i 3, i 0x02000000, p 0) p .R1'
  StrCpy $R0 ""
  ${If} $R1 P<> -1
    Call ${UN}LunaPlaceOf
    System::Call 'kernel32::CloseHandle(p R1)'
  ${EndIf}
  Pop $R1
FunctionEnd

; Whether $R0 and $R1 name one folder, in $R2: however each is spelled, and
; where a link leads from one to the other, as when Luna's folder was moved
; and a junction left in its place.
Function ${UN}LunaSameFolder
  Push $R0
  Push $R1
  StrCpy $R2 $R1
  Call ${UN}LunaFullPath
  StrCpy $R1 $R0
  StrCpy $R0 $R2
  Call ${UN}LunaFullPath
  StrCpy $R2 0
  ${If} $R0 != ""
    Call ${UN}LunaSameText
    ${If} $R2 = 0
      Call ${UN}LunaRealPath
      Push $R0
      StrCpy $R0 $R1
      Call ${UN}LunaRealPath
      Pop $R1
      ${IfThen} $R0 != "" ${|} Call ${UN}LunaSameText ${|}
    ${EndIf}
  ${EndIf}
  Pop $R1
  Pop $R0
FunctionEnd

; Whether Windows' uninstall entry is that of the Luna in $INSTDIR, in $R2.
; There is one entry, the last setup's; another copy may have written it.
Function ${UN}LunaEntryIsThisFolder
  Push $R0
  Push $R1
  ReadRegStr $R0 SHCTX "${UNINSTKEY}" "InstallLocation"
  StrCpy $R1 $R0 1
  ${If} $R1 == '"'
    StrCpy $R0 $R0 "" 1
    StrCpy $R0 $R0 -1
  ${EndIf}
  StrCpy $R1 $INSTDIR
  Call ${UN}LunaSameFolder
  Pop $R1
  Pop $R0
FunctionEnd

; The link or junction at the full path $R1 or on the way to it, in $R9;
; "" when there is none.
Function ${UN}LunaLinkOnTheWay
  Push $R0
  Push $R1
  Push $R2
  Push $R3
  StrCpy $R9 ""
  ${Do}
    StrLen $R0 "$R1"
    ${IfThen} $R0 <= 2 ${|} ${ExitDo} ${|}
    ; Any length, where it is a drive's path.
    StrCpy $R0 $R1
    StrCpy $R2 $R1 2
    ${IfThen} $R2 != "\\" ${|} StrCpy $R0 "\\?\$R1" ${|}
    System::Call 'kernel32::GetFileAttributesW(w R0) i .R2'
    ${If} $R2 <> -1
      IntOp $R3 $R2 & 0x400 ; FILE_ATTRIBUTE_REPARSE_POINT
      ${If} $R3 <> 0
        StrCpy $R9 $R1
        ${ExitDo}
      ${EndIf}
    ${EndIf}
    ${GetParent} "$R1" $R1
  ${LoopUntil} $R1 == ""
  Pop $R3
  Pop $R2
  Pop $R1
  Pop $R0
FunctionEnd

; Whose the data in the folder $R0 is by the note there (LUNA_USED_BY), in $R2:
; "" where there is no note, 1 where it names $INSTDIR and no other, else 0,
; a note that does not read or is a link included.
Function ${UN}LunaWhoNoted
  Push $0
  Push $1
  Push $R0
  Push $R1
  StrCpy $R2 0
  StrCpy $R0 "$R0\${LUNA_USED_BY}"
  System::Call 'kernel32::GetFileAttributesW(w R0) i .r0 ?e'
  Pop $1
  ${If} $0 = -1
    ; ERROR_FILE_NOT_FOUND; one that cannot be looked at is not absent.
    ${IfThen} $1 = 2 ${|} StrCpy $R2 "" ${|}
    Goto done
  ${EndIf}
  IntOp $0 $0 & 0x410 ; FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY
  ${IfThen} $0 <> 0 ${|} Goto done ${|}
  ClearErrors
  FileOpen $0 $R0 r
  ${If} ${Errors}
    ClearErrors
    Goto done
  ${EndIf}
  FileReadUTF16LE $0 $R0
  FileReadUTF16LE $0 $1
  FileClose $0
  ClearErrors
  ; One whole line and nothing after it.
  StrCpy $R1 $R0 1 -1
  ${If} $1 == ""
  ${AndIf} $R1 == "$\n"
    StrCpy $R0 $R0 -1
    StrCpy $R1 $INSTDIR
    Call ${UN}LunaSameFolder
  ${EndIf}
  done:
  Pop $R1
  Pop $R0
  Pop $1
  Pop $0
FunctionEnd
!macroend

; The folders whose Luna kept its data in %LOCALAPPDATA%\rm-luna, as each
; noted there when it started (paths.rs `note_local_data_use`): UTF-16, a
; line each.
!define LUNA_USED_BY "used-by.txt"
; Under PRODUCTKEY, a value for each folder that kept a Luna's data when it was
; uninstalled or when Luna moved away from it: how the setup knows such a
; folder again once the record names another.
!define LUNA_KEPT "Kept"

!include "items.nsh"
!insertmacro LunaItemFunctions ""
!insertmacro LunaItemFunctions "un."
!insertmacro LunaFolderFunctions ""
!insertmacro LunaFolderFunctions "un."

; What makes $INSTDIR no place for Luna as a path, in $R9 (empty when
; nothing does): a drive's root, whose ACL is the whole drive's, or a link or
; junction at the folder or on the way to it, through which a DACL set there
; would land wherever it points.
Function LunaPathProblem
  Push $R0
  Push $R1
  Push $R2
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
  ${If} $R9 == ""
    Call LunaLinkOnTheWay
    ${If} $R9 != ""
      StrCpy $R9 "$R9 is a link or junction. Choose a folder that is not reached through one."
    ${EndIf}
  ${EndIf}
  done:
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

; Whether Luna's exe is there as a plain file, in $R2.
Function LunaHasMainBinary
  Push $R0
  StrCpy $R2 0
  StrCpy $R0 "$INSTDIR\${MAINBINARYNAME}.exe"
  System::Call 'kernel32::GetFileAttributesW(w R0) i .R0'
  ${If} $R0 <> -1
    IntOp $R0 $R0 & 0x410 ; as above
    ${IfThen} $R0 = 0 ${|} StrCpy $R2 1 ${|}
  ${EndIf}
  Pop $R0
FunctionEnd

; Whether a file of Luna's data is in $INSTDIR, in $R2.
Function LunaHasDataFile
  StrCpy $R2 0
  ${If} ${FileExists} "$INSTDIR\luna.log"
  ${OrIf} ${FileExists} "$INSTDIR\settings.json"
  ${OrIf} ${FileExists} "$INSTDIR\agents.jsonl"
    StrCpy $R2 1
  ${EndIf}
FunctionEnd

; Whether $INSTDIR is on record as a folder Luna was in, in $R2: the one the
; last setup went to, or one of LUNA_KEPT's.
Function LunaIsRecorded
  Push $0
  Push $R0
  Push $R1
  StrCpy $R1 $INSTDIR
  ReadRegStr $R0 SHCTX "${PRODUCTKEY}" ""
  Call LunaSameFolder
  StrCpy $0 0
  ${DoWhile} $R2 = 0
    EnumRegValue $R0 SHCTX "${PRODUCTKEY}\${LUNA_KEPT}" $0
    ${IfThen} $R0 == "" ${|} ${ExitDo} ${|}
    Call LunaSameFolder
    IntOp $0 $0 + 1
  ${Loop}
  ClearErrors
  Pop $R1
  Pop $R0
  Pop $0
FunctionEnd

; Whether the folder holds the data of a Luna uninstalled from it, in $R2: one
; on record, with something of Luna's in it and none of its executables. An
; update never goes there. Nor does a setup where another copy keeps its data
; in it too, or may ($LunaKeptByOther 1).
Var LunaKeptByOther
Function LunaHoldsKeptData
  Push $R0
  Push $R1
  StrCpy $LunaKeptByOther 0
  StrCpy $R2 0
  ${If} $UpdateMode = 1
  ${OrIf} ${FileExists} "$INSTDIR\${MAINBINARYNAME}.exe"
  ${OrIf} ${FileExists} "$INSTDIR\uninstall.exe"
    Goto done
  ${EndIf}
  Call LunaHasDataFile
  ${If} $R2 = 1
    Call LunaIsRecorded
  ${EndIf}
  ${If} $R2 = 1
    StrCpy $R0 $INSTDIR
    Call LunaWhoNoted
    ${If} $R2 == "0"
      StrCpy $LunaKeptByOther 1
    ${Else}
      StrCpy $R2 1
    ${EndIf}
  ${EndIf}
  done:
  Pop $R1
  Pop $R0
FunctionEnd

; Whether the already checked path holds an installed Luna, in $R2: its exe
; with Luna's version resource, and either the uninstall entry naming this
; folder (a lost uninstaller, or a version the entry does not have, is put
; right by the setup) or the uninstaller beside it, any entry there is
; agreeing with the exe's full version, pre-release suffix included.
Function LunaHasAutomaticInstall
  Call LunaEntryIsThisFolder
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
  ${EndIf}
  Call LunaEntryIsThisFolder
  ${IfThen} $R2 = 1 ${|} Goto done ${|}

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
      Call LunaSameText
      IntOp $R2 1 - $R2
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
      Call LunaHoldsKeptData
      ${If} $LunaKeptByOther = 1
        StrCpy $R9 "$INSTDIR holds the data of another Luna, or of one that cannot be told: ${LUNA_USED_BY} there does not name this folder alone. Choose another folder for Luna."
      ${EndIf}
    ${EndIf}
    ${IfThen} $R2 = 1 ${|} StrCpy $R9 "" ${|}
  ${EndIf}
  Pop $R6
  Pop $R5
  Pop $R2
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

; The install folder, opened itself and not shared for deletion: no one moves
; it, or a folder above it, until LunaLetGoInstallDir.
Var LunaHeldDir
Function LunaHoldInstallDir
  Push $R0
  StrCpy $R0 $INSTDIR
  Call LunaFullPath
  StrCpy $LunaItem $R0
  StrCpy $LunaItemPlace ""
  StrCpy $LunaItemMayBeLink 1
  StrCpy $LunaItemAccess ${LUNA_HOLD}
  Call LunaOpenItem
  StrCpy $LunaHeldDir $LunaItemHandle
  ${If} $LunaHeldDir P= -1
    StrCpy $R9 "$INSTDIR could not be opened ($LunaItemError $LunaItemLink). Luna was not installed."
    ${If} $LunaItemError == "unnamed"
      StrCpy $R9 "The drive of $INSTDIR does not tell where a folder on it is, so Luna cannot be installed there safely. Choose a folder on another drive."
    ${EndIf}
    !insertmacro LunaRefuse
  ${EndIf}
  Pop $R0
FunctionEnd
Function LunaLetGoInstallDir
  System::Call 'kernel32::CloseHandle(p $LunaHeldDir)'
FunctionEnd

; Takes PATH away where it is a link: what is then written there goes nowhere
; else. Of a PATH that is none, nothing.
!macro LunaRemoveLink PATH
  StrCpy $R0 "${PATH}"
  Call LunaRemoveLinkAt
!macroend
Function LunaRemoveLinkAt
  Push $R1
  Call LunaFullPath
  System::Call 'kernel32::GetFileAttributesW(w R0) i .R1'
  ${If} $R1 <> -1
    IntOp $R1 $R1 & 0x400 ; FILE_ATTRIBUTE_REPARSE_POINT
    ${If} $R1 <> 0
      StrCpy $LunaItem $R0
      StrCpy $LunaItemPlace ""
      StrCpy $LunaItemMayBeLink 1
      Call LunaDeleteItem
    ${EndIf}
  ${EndIf}
  Pop $R1
FunctionEnd

; Whether $INSTDIR will do for Luna; $LunaClaimInside, whether it holds anything.
Function LunaCheckInstallDir
  Push $R0
  Push $R1
  Push $R2
  Push $R3
  Push $R4
  Push $R7
  Push $R9
  ; Kept from moving until Luna's files are in it, then looked at.
  Call LunaHoldInstallDir
  Call LunaPathProblem
  ${If} $R9 != ""
    !insertmacro LunaRefuse
  ${EndIf}
  Call LunaInstallContentsProblem
  ${If} $R9 != ""
    !insertmacro LunaRefuse
  ${EndIf}
  StrCpy $LunaClaimInside $R4
  Pop $R9
  Pop $R7
  Pop $R4
  Pop $R3
  Pop $R2
  Pop $R1
  Pop $R0
FunctionEnd

Function LunaClaimInstallDir
  ; The steps after this hook keep their registers.
  Push $R0
  Push $R1
  Push $R2
  Push $R3
  Push $R7
  Push $R9
  Call LunaInstallDirWasChosen
  ; Kept data has been without Luna to watch over its permissions.
  ${IfThen} $R2 = 0 ${|} Call LunaHoldsKeptData ${|}
  ${If} $R2 = 0
    ${If} $LunaCreatedInstallDir <> 1
    ${OrIf} $LunaClaimInside = 1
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

  ; The folder has these three and nothing it inherits, all in it inherits
  ; them and has nothing of its own; and all is the installing user's, so that
  ; no one else keeps an owner's say over it. Set on each item by its handle
  ; (items.nsh), which a link inside does not lead out of the folder: not by
  ; `icacls /T`, which goes through a junction even with /L, and with /C says
  ; nothing of what it could not change. Auto-inherited, asked for with AR.
  StrCpy $R0 "D:PARAI(A;OICI;FA;;;$R7)(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"
  StrCpy $R0 "O:$R7$R0"
  System::Call 'advapi32::ConvertStringSecurityDescriptorToSecurityDescriptorW(w R0, i 1, *p .R1, p 0) i .R2'
  StrCpy $LunaClaimRoot $R1
  StrCpy $R0 "D:ARAI(A;OICIID;FA;;;$R7)(A;OICIID;FA;;;SY)(A;OICIID;FA;;;BA)"
  StrCpy $R0 "O:$R7$R0"
  System::Call 'advapi32::ConvertStringSecurityDescriptorToSecurityDescriptorW(w R0, i 1, *p .R1, p 0) i .R3'
  StrCpy $LunaClaimFolder $R1
  IntOp $R2 $R2 & $R3
  StrCpy $R0 "D:ARAI(A;ID;FA;;;$R7)(A;ID;FA;;;SY)(A;ID;FA;;;BA)"
  StrCpy $R0 "O:$R7$R0"
  System::Call 'advapi32::ConvertStringSecurityDescriptorToSecurityDescriptorW(w R0, i 1, *p .R1, p 0) i .R3'
  StrCpy $LunaClaimFile $R1
  IntOp $R2 $R2 & $R3
  ${If} $R2 = 0
    StrCpy $R9 "Could not make $INSTDIR private to you (no permissions for $R7). Luna was not installed."
    !insertmacro LunaRefuse
  ${EndIf}
  StrCpy $LunaClaimFailed 0
  StrCpy $LunaClaimFirst ""
  StrCpy $R0 $INSTDIR
  Call LunaFullPath
  StrCpy $LunaItem $R0
  StrCpy $LunaItemPlace ""
  StrCpy $LunaItemMayBeLink 0
  Call LunaClaimItem
  System::Call 'kernel32::LocalFree(p $LunaClaimRoot)'
  System::Call 'kernel32::LocalFree(p $LunaClaimFolder)'
  System::Call 'kernel32::LocalFree(p $LunaClaimFile)'
  ${If} $LunaClaimFailed <> 0
    StrCpy $R9 "Could not make all of $INSTDIR private to you: $LunaClaimFailed of what is in it stayed as it was, first $LunaClaimFirst (Windows error $LunaClaimError). The rest is private now, no file was changed or deleted, and Luna was not installed. Move that out of the folder, or make it yours, then run this setup again."
    !insertmacro LunaRefuse
  ${EndIf}

  ; Luna's note that a pass made its folder private (paths.rs
  ; `verified_marker`) is never taken from a folder that was open: the next
  ; start makes and verifies its own. A link at `core`, where Luna runs its
  ; core's copy of the exe from, goes: what it leads to was not made private.
  !insertmacro LunaRemoveLink "$INSTDIR\core"
  !insertmacro LunaRemove "" "$INSTDIR\core\private-verified"
  ${If} $LunaLeft != ""
    StrCpy $R9 "Luna was not installed: this could not be removed.$LunaLeft"
    !insertmacro LunaRefuse
  ${EndIf}
  done:
  Pop $R9
  Pop $R7
  Pop $R3
  Pop $R2
  Pop $R1
  Pop $R0
FunctionEnd
!pragma warning pop

; Whether this install's data is in %LOCALAPPDATA%\rm-luna rather than in
; the install folder, $LunaLocalData 1: as Luna decides it (paths.rs
; `data_dir`), by whether the install folder takes a file. Where it does,
; that folder is another Luna's (an install there, a portable copy's), and
; is left alone; where it does not, it still may be, and
; un.LunaLocalDataIsOurs asks for the proof.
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

; %LOCALAPPDATA%\rm-luna, by the path this Luna is at where it is in it, as a
; junction there may lead here (un.LunaFindData).
Var LunaLocalDir

; Whether %LOCALAPPDATA%\rm-luna is shown to be this install's alone,
; $LunaLocalOurs 1: the note there names this folder and no other, no Luna is
; installed there, and no link leads to it. Anything else, a note that is
; missing or does not read included, is no proof, and nothing there is then
; stopped, undone or deleted. A folder that is not there is no one's. Where
; this Luna is the one installed there (the default folder before 0.31), the
; folder is its own unless a note names another copy too.
Var LunaLocalOurs
Function un.LunaLocalDataIsOurs
  Push $0
  Push $1
  Push $R0
  Push $R1
  Push $R2
  Push $R9
  StrCpy $LunaLocalOurs 0
  StrCpy $R0 $LunaLocalDir
  System::Call 'kernel32::GetFileAttributesW(w R0) i .r0 ?e'
  Pop $1
  ${If} $0 = -1
    ; ERROR_FILE_NOT_FOUND; one that cannot be looked at is not absent.
    ${IfThen} $1 = 2 ${|} StrCpy $LunaLocalOurs 1 ${|}
    Goto done
  ${EndIf}
  StrCpy $R1 $INSTDIR
  Call un.LunaSameFolder
  Call un.LunaFullPath
  StrCpy $R1 $R0
  Call un.LunaLinkOnTheWay
  ${If} $R0 == ""
  ${OrIf} $R9 != ""
    Goto done
  ${EndIf}
  ${If} $R2 = 0
    ${If} ${FileExists} "$R0\${MAINBINARYNAME}.exe"
    ${OrIf} ${FileExists} "$R0\uninstall.exe"
      Goto done
    ${EndIf}
  ${EndIf}
  StrCpy $LunaLocalOurs $R2
  Call un.LunaWhoNoted
  ${IfThen} $R2 != "" ${|} StrCpy $LunaLocalOurs $R2 ${|}
  done:
  Pop $R9
  Pop $R2
  Pop $R1
  Pop $R0
  Pop $1
  Pop $0
FunctionEnd

; Where this Luna's data is, and whether that is shown to be its own, for the
; steps that ask, each just before it acts: another copy may have been started
; while the uninstaller waited for a core or for an answer.
; $LunaInLocalDir: whether it is installed in %LOCALAPPDATA%\rm-luna itself,
; its data then there too, and maybe others'.
Var LunaInLocalDir
Function un.LunaFindData
  Push $R0
  Push $R1
  Push $R2
  Call un.LunaDataIsLocal
  StrCpy $R0 "$LOCALAPPDATA\${LOCALDIR}"
  StrCpy $R1 $INSTDIR
  Call un.LunaSameFolder
  StrCpy $LunaInLocalDir $R2
  StrCpy $LunaLocalDir $R0
  ${If} $R2 = 1
    StrCpy $LunaLocalData 1
    StrCpy $LunaLocalDir $INSTDIR
  ${EndIf}
  StrCpy $LunaLocalOurs 0
  ${If} $LunaLocalData = 1
    Call un.LunaLocalDataIsOurs
  ${EndIf}
  Pop $R2
  Pop $R1
  Pop $R0
FunctionEnd

; `luna --hooks-left`'s exit code where hooks of Luna's Library are still in
; the accounts (src/library/hooks/mod.rs).
!define LUNA_HOOKS_LEFT 3

; The accounts' CLIs run the Library's hooks by themselves, from the data
; folder, which stays: with Luna gone nothing takes them out. Said before
; anything is closed or removed, with a way back. An update keeps them, and
; a silent or passive uninstall has no one to ask: there the log says it.
; Where the data folder is not shown to be this Luna's alone, they may be
; another's as well, which taking them out would stop there too.
Function un.LunaHooksLeft
  ${If} $UpdateMode = 1
    Return
  ${EndIf}
  Push $0
  Push $1
  nsExec::Exec '"$INSTDIR\${MAINBINARYNAME}.exe" --hooks-left'
  Pop $0
  ${If} $0 == ${LUNA_HOOKS_LEFT}
    Call un.LunaFindData
    StrCpy $1 "$INSTDIR\library-hooks"
    ${If} $LunaLocalData = 1
      StrCpy $1 "$LOCALAPPDATA\${LOCALDIR}\library-hooks"
    ${EndIf}
    ${If} $LunaLocalData = 1
    ${AndIf} $LunaLocalOurs <> 1
      StrCpy $1 "Hooks from Luna's Library stay in your accounts and keep running. Another Luna may use them too. If none does and you want to stop them, cancel and take them out of your accounts in Library first."
    ${Else}
      StrCpy $1 "Hooks from Luna's Library stay in your accounts and keep running. To stop them, cancel and take them out of your accounts in Library first. If you delete $1 later, they fail."
    ${EndIf}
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

; What is this copy's of the names every Luna shares, read before anything is
; removed: Windows' uninstall entry and the record of the install folder,
; each the last setup's, and the RunOnce value of the Luna that asked for a
; restart. 1 only where it names this folder.
Var LunaEntryIsOurs
Var LunaRecordIsOurs
Var LunaRunOnceIsOurs
Function un.LunaReadWhatIsOurs
  Push $R0
  Push $R1
  Push $R2
  Call un.LunaEntryIsThisFolder
  StrCpy $LunaEntryIsOurs $R2
  StrCpy $R1 $INSTDIR
  ReadRegStr $R0 SHCTX "${PRODUCTKEY}" ""
  Call un.LunaSameFolder
  StrCpy $LunaRecordIsOurs $R2
  ; `"<folder>\rm-luna.exe"` (power/machine.rs `run_once_command`).
  ReadRegStr $R0 HKCU "Software\Microsoft\Windows\CurrentVersion\RunOnce" "${BUNDLEID}"
  StrCpy $R0 $R0 "" 1
  ${GetParent} "$R0" $R0
  Call un.LunaSameFolder
  StrCpy $LunaRunOnceIsOurs $R2
  ClearErrors
  Pop $R2
  Pop $R1
  Pop $R0
FunctionEnd

; Deletes $R0, a name in %LOCALAPPDATA%\rm-luna, where that folder is shown to be
; this Luna's alone, asked again now.
Function un.LunaRemoveShared
  Call un.LunaFindData
  StrCpy $R0 "$LunaLocalDir\$R0"
  ${If} $LunaLocalData = 1
  ${AndIf} $LunaLocalOurs = 1
    !insertmacro LunaRemove "un." "$R0"
  ${ElseIf} ${FileExists} "$R0"
    StrCpy $LunaItem $R0
    StrCpy $LunaItemError "other"
    Call un.LunaLeaveItem
  ${EndIf}
FunctionEnd

; Takes this Luna's line off the note in %LOCALAPPDATA%\rm-luna, for the copies
; that stay, and the note with its last line. Held open for itself alone, so
; that no copy adds its own meanwhile; read whole before it is changed, and
; left as it is where a line of it does not read.
Function un.LunaTakeOffNote
  Push $0
  Push $1
  Push $2
  Push $3
  Push $4
  Push $R0
  Push $R1
  Push $R2
  Push $R9
  StrCpy $R0 "$LunaLocalDir\${LUNA_USED_BY}"
  ; GENERIC_READ | GENERIC_WRITE | DELETE; OPEN_EXISTING;
  ; FILE_FLAG_OPEN_REPARSE_POINT.
  System::Call 'kernel32::CreateFileW(w R0, i 0xC0010000, i 0, p 0, i 3, i 0x00200000, p 0) p .r0'
  ${If} $0 P= -1
    Goto done
  ${EndIf}
  Call un.LunaFullPath
  StrCpy $R1 $R0
  Call un.LunaLinkOnTheWay
  ${IfThen} $R9 != "" ${|} Goto close ${|}
  ; $1 this Luna's lines, $2 the others'.
  StrCpy $1 0
  StrCpy $2 0
  ${Do}
    ClearErrors
    FileReadUTF16LE $0 $R0
    ${IfThen} $R0 == "" ${|} ${ExitDo} ${|}
    StrCpy $R1 $R0 1 -1
    ${IfThen} $R1 != "$\n" ${|} Goto close ${|}
    StrCpy $R0 $R0 -1
    StrCpy $R1 $INSTDIR
    Call un.LunaSameFolder
    IntOp $1 $1 + $R2
    IntOp $2 $2 + 1
    IntOp $2 $2 - $R2
  ${Loop}
  ${IfThen} $1 = 0 ${|} Goto close ${|}
  ${If} $2 = 0
    StrCpy $LunaItemHandle $0
    Call un.LunaDropItem
    Goto close
  ${EndIf}
  ; The others' lines move up: $3 where the next is read, $4 where it goes.
  StrCpy $3 0
  StrCpy $4 0
  ${Do}
    ClearErrors
    FileSeek $0 $3 SET
    FileReadUTF16LE $0 $R0
    ${IfThen} $R0 == "" ${|} ${ExitDo} ${|}
    FileSeek $0 0 CUR $3
    StrCpy $R1 $R0
    StrCpy $R0 $R0 -1
    Push $R1
    StrCpy $R1 $INSTDIR
    Call un.LunaSameFolder
    Pop $R1
    ${If} $R2 = 0
      FileSeek $0 $4 SET
      FileWriteUTF16LE $0 $R1
      FileSeek $0 0 CUR $4
    ${EndIf}
  ${Loop}
  FileSeek $0 $4 SET
  System::Call 'kernel32::SetEndOfFile(p r0)'
  close:
  System::Call 'kernel32::CloseHandle(p r0)'
  done:
  ClearErrors
  Pop $R9
  Pop $R2
  Pop $R1
  Pop $R0
  Pop $4
  Pop $3
  Pop $2
  Pop $1
  Pop $0
FunctionEnd

; Whether $INSTDIR still holds something, in $R2; one that cannot be looked
; into may.
Function un.LunaDataStays
  Push $0
  Push $1
  StrCpy $R2 0
  ${If} ${FileExists} "$INSTDIR\*.*"
    ClearErrors
    FindFirst $0 $1 "$INSTDIR\*"
    ${IfThen} ${Errors} ${|} StrCpy $R2 1 ${|}
    ${DoWhile} $1 != ""
      ${If} $1 != "."
      ${AndIf} $1 != ".."
        StrCpy $R2 1
      ${EndIf}
      FindNext $0 $1
    ${Loop}
    FindClose $0
  ${EndIf}
  ClearErrors
  Pop $1
  Pop $0
FunctionEnd

; The install folder goes only empty: it is the data folder too.
Function un.LunaRemoveEmptyDir
  Push $R0
  StrCpy $R0 $INSTDIR
  Call un.LunaFullPath
  StrCpy $LunaItem $R0
  StrCpy $LunaItemPlace ""
  StrCpy $LunaItemMayBeLink 0
  StrCpy $LunaItemAccess ${LUNA_DELETE}
  Call un.LunaOpenItem
  ${If} $LunaItemHandle P<> -1
    Call un.LunaDropItem
    !insertmacro LunaCloseItem
  ${EndIf}
  Pop $R0
FunctionEnd

; Says $R9: in the log, to the caller's console when silent, else in a message,
; as the setup's refusals are when passive too.
Function un.LunaSay
  DetailPrint "$R9"
  Call un.LunaTellCaller
  ${IfNot} ${Silent}
  ${AndIf} $UpdateMode <> 1
    MessageBox MB_ICONINFORMATION|MB_OK "$R9"
  ${EndIf}
FunctionEnd

; Refuses, before anything is stopped or removed, where nothing in the install
; folder could be: a link leads to it, which no delete goes through, or its
; drive does not tell where it is.
Function un.LunaCheckInstallDir
  StrCpy $R0 $INSTDIR
  Call un.LunaFullPath
  StrCpy $LunaItem $R0
  StrCpy $LunaItemPlace ""
  StrCpy $LunaItemMayBeLink 0
  StrCpy $LunaItemAccess ${LUNA_HOLD}
  Call un.LunaOpenItem
  ${If} $LunaItemHandle P<> -1
    !insertmacro LunaCloseItem
    Return
  ${EndIf}
  ${If} $LunaItemError == "link"
    StrCpy $R9 "Nothing was removed: $LunaItemLink is a link or junction, and Luna's folder is behind it."
    Call un.LunaRealPath
    StrCpy $R1 $R0 "" 4
    StrCpy $R2 $R1 4
    ${If} $R2 == "UNC\"
      StrCpy $R1 $R1 "" 3
      StrCpy $R1 "\$R1"
    ${EndIf}
    ${If} $R0 != ""
    ${AndIf} $R1 != $LunaItem
      StrCpy $R9 "$R9 It is really in $R1: run uninstall.exe there."
    ${Else}
      StrCpy $R9 "$R9 Put the folder back where Luna was installed, then uninstall again."
    ${EndIf}
  ${ElseIf} $LunaItemError == "unnamed"
    StrCpy $R9 "Nothing was removed: the drive of $INSTDIR does not tell where a folder on it is, so Luna cannot be removed from there safely. Move the folder to another drive, run Luna Setup for it there, then uninstall that one."
  ${Else}
    Return
  ${EndIf}
  Call un.LunaSay
  SetErrorLevel 2
  Abort
FunctionEnd

; Whether the data in %LOCALAPPDATA%\rm-luna was shown to be this Luna's before
; its core was stopped: where it was not, the person has been told already.
Var LunaLocalWasOurs

; Whether the uninstaller knows Luna's window closed (LunaCheckIfRunning, in
; installer.nsi) and its core stopped (NSIS_HOOK_PREUNINSTALL): 1 only then.
; The NVIDIA undo waits for both.
Var LunaAppClosed
Var LunaCoreStopped

!macro NSIS_HOOK_PREUNINSTALL
  Call un.LunaFindData
  StrCpy $LunaLocalWasOurs $LunaLocalOurs
  ; The sessions run in Luna's core, a process started from a copy of the exe
  ; under the data folder. Left running, it would keep its sessions going with
  ; no Luna to reach them, and hold files the uninstaller has to remove. Asked
  ; to stop, it has each session quit first; this waits until it is gone.
  StrCpy $LunaCoreStopped 0
  ${If} $LunaLocalData = 1
  ${AndIf} $LunaLocalOurs <> 1
    ; The exe would find another Luna's core there, and its sessions.
    StrCpy $R9 "Luna's data in $LOCALAPPDATA\${LOCALDIR} is left as it is: it could not be shown to be this Luna's alone. A Luna core running from there keeps running, with its sessions, and Luna's G-SYNC profile in NVIDIA's settings stays. Hooks from its Library that are in your accounts run from there too. If no other Luna uses that folder and you do not need what it holds, restart Windows, then delete it yourself."
    Call un.LunaSay
  ${Else}
    nsExec::Exec '"$INSTDIR\${MAINBINARYNAME}.exe" --stop-core'
    Pop $0
    ; The copies of the exe the core ran from are program, not data: they go
    ; with it. They sit in the data folder, which is the install folder when
    ; that is writable and %LOCALAPPDATA%\rm-luna otherwise. Only once no core
    ; runs (exit 0): one still running (held for an update under way, which
    ; stops only for the window that asked for it) keeps its folder, whose
    ; core.json is how a window finds it and whose lock keeps a second core
    ; from starting beside it. A job keeper can still hold an executable
    ; copy open: it stays, and is told.
    ${If} $0 == 0
      StrCpy $LunaCoreStopped 1
      ${If} $LunaInLocalDir <> 1
        !insertmacro LunaRemove "un." "$INSTDIR\core"
      ${EndIf}
      ${If} $LunaLocalWasOurs = 1
        StrCpy $R0 "core"
        Call un.LunaRemoveShared
      ${EndIf}
    ${Else}
      StrCpy $R9 "A Luna core is still running (luna --stop-core: $0): it goes on with its sessions, and its folder is left in place."
      Call un.LunaSay
    ${EndIf}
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
  ; Its record is in the data folder; said already (NSIS_HOOK_PREUNINSTALL).
  Call un.LunaFindData
  ${If} $LunaLocalData = 1
  ${AndIf} $LunaLocalOurs <> 1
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
  ; The box clears the profile of the WebView that Luna had up to 0.19, in the
  ; data folder. Not on an update, which uninstalls first.
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    ${If} $LunaInLocalDir <> 1
      !insertmacro LunaRemove "un." "$INSTDIR\webview"
    ${EndIf}
    ${If} $LunaLocalWasOurs = 1
      StrCpy $R0 "webview"
      Call un.LunaRemoveShared
    ${EndIf}
  ${EndIf}
  ; This Luna keeps no data there any more: the copies that do are left on the
  ; note, and the last of them is then shown to be alone. Not while its own core
  ; still runs there.
  ${If} $UpdateMode <> 1
    ${If} $LunaCoreStopped = 1
    ${OrIf} $LunaLocalWasOurs <> 1
      Call un.LunaTakeOffNote
    ${EndIf}
  ${EndIf}
!macroend
