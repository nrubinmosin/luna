; What the setup and the uninstaller do to files and folders that are there
; already: delete them, or make them the user's alone. Not with NSIS's Delete
; and RMDir /r, nor with icacls /T: those go by path, and through a junction
; inside the folder, whatever that leads to.
;
; Each item is opened itself (of a link, the link and never what it leads to)
; and shown by its handle to be where it is meant to be; what is done is done
; through that handle. The first one stays open, not shared for deletion, while
; what is in it is worked through: Windows then lets no one move it or a folder
; above it, and a link put in their place since the check shows in the handle's
; path. So another user of this PC, whom a folder above may be open to, cannot
; turn either to files that are not Luna's.
;
; Included by hooks.nsh, whose LunaLinkOnTheWay it uses.

; The item to open, its full path, and where its handle must say it is: ""
; for the first one, which no link may be at or on the way to.
Var LunaItem
Var LunaItemPlace
Var LunaItemAccess
; 1 where the first item may itself be a link, to be taken away.
Var LunaItemMayBeLink
; What comes back: -1 for the handle when it could not be opened or is not
; where it is meant to be, and then why: Windows' error, "link", "moved" or
; "unnamed", where its drive does not tell where anything is.
Var LunaItemHandle
Var LunaItemAttributes
Var LunaItemError
; The link found at the first item or on the way to it.
Var LunaItemLink
; The item's path as Windows takes one of any length.
Var LunaItemLong
; How the first item's place names its volume, and so every other's.
Var LunaItemForm

; What stays though it was to go, for the person: a line each.
Var LunaLeft
Var LunaLeftLink
Var LunaLeftMore

; FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES: enough to keep it from moving.
!define LUNA_HOLD 0x81
; DELETE, WRITE_DAC and WRITE_OWNER, each with FILE_READ_ATTRIBUTES.
!define LUNA_DELETE 0x10080
!define LUNA_WRITE_DAC 0x40080
!define LUNA_WRITE_OWNER 0x80080

!macro LunaCloseItem
  System::Call 'kernel32::CloseHandle(p $LunaItemHandle)'
!macroend

!macro LunaItemFunctions UN
; Whether $R0 and $R1 are one name as NTFS compares them, in $R2: unit by
; unit but for the case. NSIS's own == goes by the language, in which
; "Straße" is "Strasse", two folders on disk.
Function ${UN}LunaSameText
  System::Call 'kernel32::CompareStringOrdinal(w R0, i -1, w R1, i -1, i 1) i .R2'
  ${If} $R2 = 2 ; CSTR_EQUAL
    StrCpy $R2 1
  ${Else}
    StrCpy $R2 0
  ${EndIf}
FunctionEnd

; Where the handle $R1's file is, its volume named as $LunaItemForm says, in $R0;
; "" when that cannot be told.
Function ${UN}LunaPlaceOf
  Push $0
  System::Call 'kernel32::GetFinalPathNameByHandleW(p R1, w .R0, i ${NSIS_MAX_STRLEN}, i $LunaItemForm) i .r0'
  ${If} $0 = 0
  ${OrIf} $0 >= ${NSIS_MAX_STRLEN}
    StrCpy $R0 ""
  ${EndIf}
  Pop $0
FunctionEnd

Function ${UN}LunaOpenItem
  Push $0
  Push $1
  Push $R0
  Push $R1
  Push $R2
  Push $R9
  StrCpy $0 $LunaItem 2
  ${If} $0 == "\\"
    StrCpy $0 $LunaItem "" 1
    StrCpy $LunaItemLong "\\?\UNC$0"
  ${Else}
    StrCpy $LunaItemLong "\\?\$LunaItem"
  ${EndIf}
  StrCpy $LunaItemAttributes 0
  ; Shared for reading and writing, not for deleting; OPEN_EXISTING;
  ; FILE_FLAG_BACKUP_SEMANTICS (a folder) | FILE_FLAG_OPEN_REPARSE_POINT.
  StrCpy $0 $LunaItemLong
  System::Call 'kernel32::CreateFileW(w r0, i $LunaItemAccess, i 3, p 0, i 3, i 0x02200000, p 0) p .r1 ?e'
  Pop $LunaItemError
  StrCpy $LunaItemHandle $1
  ${If} $LunaItemHandle P= -1
    Goto done
  ${EndIf}
  StrCpy $R1 $LunaItemHandle
  ${If} $LunaItemPlace == ""
    ; By the drive's letter, else by the volume's GUID, its device or not at
    ; all: some RAM disks have only the last two.
    StrCpy $R9 0
    !ifdef LUNA_CASES
      ReadEnvStr $R9 LUNA_CASES_PLACES
    !endif
    ${For} $R2 $R9 3
      StrCpy $LunaItemForm "0124" 1 $R2
      Call ${UN}LunaPlaceOf
      ${IfThen} $R0 != "" ${|} ${ExitFor} ${|}
    ${Next}
    ${If} $R2 > 3
      StrCpy $LunaItemError "unnamed"
      Goto refuse
    ${EndIf}
  ${Else}
    Call ${UN}LunaPlaceOf
  ${EndIf}
  StrCpy $0 $R0
  ${If} $LunaItemPlace == ""
    ; Asked only now that it is held: what was found before may have moved.
    StrCpy $R1 $LunaItem
    ${If} $LunaItemMayBeLink = 1
      ${GetParent} "$R1" $R1
    ${EndIf}
    Call ${UN}LunaLinkOnTheWay
    ${If} $R9 != ""
      StrCpy $LunaItemLink $R9
      StrCpy $LunaItemError "link"
      Goto refuse
    ${EndIf}
    ; And once more by its path: a link gone from it by now may have led the
    ; first opening elsewhere.
    StrCpy $R0 $LunaItemLong
    System::Call 'kernel32::CreateFileW(w R0, i 0x80, i 7, p 0, i 3, i 0x02200000, p 0) p .R1'
    StrCpy $R0 ""
    ${If} $R1 P<> -1
      Call ${UN}LunaPlaceOf
      System::Call 'kernel32::CloseHandle(p R1)'
    ${EndIf}
    StrCpy $LunaItemPlace $0
  ${EndIf}
  StrCpy $R1 $LunaItemPlace
  Call ${UN}LunaSameText
  ${If} $R2 = 0
    StrCpy $LunaItemError "moved"
    Goto refuse
  ${EndIf}
  ; BY_HANDLE_FILE_INFORMATION, 52 bytes: the attributes come first.
  System::Alloc 52
  Pop $0
  System::Call 'kernel32::GetFileInformationByHandle(p $LunaItemHandle, p r0) i .r1 ?e'
  Pop $LunaItemError
  System::Call '*$0(i .R0)'
  System::Free $0
  ${If} $1 <> 0
    StrCpy $LunaItemAttributes $R0
    Goto done
  ${EndIf}
  refuse:
  !insertmacro LunaCloseItem
  StrCpy $LunaItemHandle -1
  done:
  Pop $R9
  Pop $R2
  Pop $R1
  Pop $R0
  Pop $1
  Pop $0
FunctionEnd

; Notes that $LunaItem stays, and why ($LunaItemError): in the log now, for the
; person at the end. A link that several were to go through is told once.
Function ${UN}LunaLeaveItem
  Push $0
  ${If} $LunaItemError == "link"
    ${If} $LunaLeftLink == $LunaItemLink
      Goto done
    ${EndIf}
    StrCpy $LunaLeftLink $LunaItemLink
    StrCpy $0 "$LunaItem ($LunaItemLink is a link or junction)"
  ${ElseIf} $LunaItemError == "moved"
    StrCpy $0 "$LunaItem (it is not where it was)"
  ${ElseIf} $LunaItemError == "other"
    StrCpy $0 "$LunaItem (another Luna's)"
  ${ElseIf} $LunaItemError == "unnamed"
    StrCpy $0 "$LunaItem (its drive does not tell where it is)"
  ${ElseIf} $LunaItemError == "long"
    StrCpy $0 "$LunaItem (its path is too long)"
  ${ElseIf} $LunaItemError = 5
  ${OrIf} $LunaItemError = 32
    StrCpy $0 "$LunaItem (in use, or not yours to change)"
  ${Else}
    StrCpy $0 "$LunaItem (Windows error $LunaItemError)"
  ${EndIf}
  DetailPrint "Left as it is: $0"
  Push $1
  StrLen $1 "$LunaLeft$0"
  ${If} $1 < 500
    StrCpy $LunaLeft "$LunaLeft$\n$0"
  ${Else}
    StrCpy $LunaLeftMore "$\nand more, which the details list."
  ${EndIf}
  Pop $1
  done:
  Pop $0
FunctionEnd

; Deletes $LunaItem and, of a folder, all in it. A link inside goes itself.
; One that cannot go is noted (LunaLeaveItem), and the rest goes on.
Function ${UN}LunaDeleteItem
  Push $0
  Push $1
  Push $2
  Push $3
  Push $4
  Push $5
  StrCpy $0 $LunaItem
  StrCpy $5 0
  StrCpy $LunaItemAccess ${LUNA_DELETE}
  Call ${UN}LunaOpenItem
  ${If} $LunaItemHandle P= -1
    ; ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND: gone already.
    ${If} $LunaItemError == 2
    ${OrIf} $LunaItemError == 3
      Goto done
    ${EndIf}
    ${If} $LunaItemError == 5
    ${OrIf} $LunaItemError == 32
      ; A folder that may not go itself (a program has it open): what is in
      ; it still does.
      StrCpy $5 $LunaItemError
      StrCpy $LunaItemAccess ${LUNA_HOLD}
      Call ${UN}LunaOpenItem
    ${EndIf}
    ${If} $LunaItemHandle P= -1
      Call ${UN}LunaLeaveItem
      Goto done
    ${EndIf}
  ${EndIf}
  StrCpy $1 $LunaItemHandle
  StrCpy $2 $LunaItemPlace
  IntOp $3 $LunaItemAttributes & 0x410 ; FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY
  ${If} $3 = 0x10
    ClearErrors
    FindFirst $3 $4 "$LunaItemLong\*"
    ; One that cannot be listed stays, and is named.
    ${IfThen} ${Errors} ${|} StrCpy $5 5 ${|}
    ${DoWhile} $4 != ""
      ${If} $4 != "."
      ${AndIf} $4 != ".."
        StrCpy $LunaItem "$0\$4"
        StrCpy $LunaItemPlace "$2\$4"
        Call ${UN}LunaItemFits
        ${If} $LunaItemError == "long"
          Call ${UN}LunaLeaveItem
        ${Else}
          Call ${UN}LunaDeleteItem
        ${EndIf}
      ${EndIf}
      FindNext $3 $4
    ${Loop}
    FindClose $3
  ${EndIf}
  ${If} $5 = 0
    StrCpy $LunaItemHandle $1
    Call ${UN}LunaDropItem
    StrCpy $5 $LunaItemError
  ${EndIf}
  System::Call 'kernel32::CloseHandle(p r1)'
  ; ERROR_DIR_NOT_EMPTY: what is still in it has been noted.
  ${If} $5 <> 0
  ${AndIf} $5 <> 145
    StrCpy $LunaItem $0
    StrCpy $LunaItemError $5
    Call ${UN}LunaLeaveItem
  ${EndIf}
  done:
  ClearErrors
  Pop $5
  Pop $4
  Pop $3
  Pop $2
  Pop $1
  Pop $0
FunctionEnd

; Whether NSIS's strings hold $LunaItemPlace, the longer of the two:
; $LunaItemError "long" where it may have been cut.
Function ${UN}LunaItemFits
  Push $0
  Push $1
  StrCpy $LunaItemError ""
  StrLen $0 $LunaItemPlace
  IntOp $1 ${NSIS_MAX_STRLEN} - 8
  ${If} $0 >= $1
    StrCpy $LunaItemError "long"
  ${EndIf}
  Pop $1
  Pop $0
FunctionEnd

; Deletes what $LunaItemHandle has open for it, once the handle is closed;
; $LunaItemError 0 or why not. FileDispositionInfoEx: the name goes at once,
; and so does a read-only file; a volume that has no such thing (FAT) takes
; FileDispositionInfo.
Function ${UN}LunaDropItem
  Push $0
  System::Call 'kernel32::SetFileInformationByHandle(p $LunaItemHandle, i 21, *i 0x13, i 4) i .r0 ?e'
  Pop $LunaItemError
  ${If} $0 = 0
  ${AndIf} $LunaItemError <> 145
    System::Call 'kernel32::SetFileInformationByHandle(p $LunaItemHandle, i 4, *i 1, i 1) i .r0 ?e'
    Pop $LunaItemError
  ${EndIf}
  ${If} $0 <> 0
    StrCpy $LunaItemError 0
  ${EndIf}
  Pop $0
FunctionEnd
!macroend

; Deletes PATH, a file or a folder with all in it, unless a link or junction
; is at it or on the way to it: what that leads to is not this install's.
!macro LunaRemove UN PATH
  Push $R0
  StrCpy $R0 "${PATH}"
  Call ${UN}LunaFullPath
  StrCpy $LunaItem $R0
  StrCpy $LunaItemPlace ""
  StrCpy $LunaItemMayBeLink 0
  ${If} $LunaItem != ""
    Call ${UN}LunaDeleteItem
  ${EndIf}
  Pop $R0
!macroend

; What the setup makes private: how many items it could not, the first of them
; and why.
Var LunaClaimFailed
Var LunaClaimFirst
Var LunaClaimError
; The security descriptors, for the install folder, a folder and a file in it.
Var LunaClaimRoot
Var LunaClaimFolder
Var LunaClaimFile
; 1 to go into the folder.
Var LunaClaimInside

; Makes $LunaItem the user's: the DACL first, which gives the right to change
; the owner. What is set is just what it is given here, no propagation of
; Windows' own; a link gets it itself. A failure is counted, and the rest goes
; on, so that as much as can be is private.
Function LunaClaimItem
  Push $0
  Push $1
  Push $2
  Push $3
  Push $4
  StrCpy $0 $LunaItem
  StrCpy $4 $LunaClaimRoot
  ${If} $LunaItemPlace != ""
    StrCpy $4 ""
  ${EndIf}
  StrCpy $LunaItemAccess ${LUNA_WRITE_DAC}
  Call LunaOpenItem
  ${If} $LunaItemHandle P= -1
    Goto closed
  ${EndIf}
  StrCpy $2 $LunaItemPlace
  ${If} $4 == ""
    IntOp $1 $LunaItemAttributes & 0x10 ; FILE_ATTRIBUTE_DIRECTORY
    StrCpy $4 $LunaClaimFile
    ${IfThen} $1 <> 0 ${|} StrCpy $4 $LunaClaimFolder ${|}
  ${EndIf}
  ; DACL_SECURITY_INFORMATION, then OWNER_SECURITY_INFORMATION.
  System::Call 'advapi32::SetKernelObjectSecurity(p $LunaItemHandle, i 4, p r4) i .r1 ?e'
  Pop $LunaItemError
  !insertmacro LunaCloseItem
  ${IfThen} $1 = 0 ${|} Goto failed ${|}
  StrCpy $LunaItemAccess ${LUNA_WRITE_OWNER}
  Call LunaOpenItem
  ${IfThen} $LunaItemHandle P= -1 ${|} Goto closed ${|}
  System::Call 'advapi32::SetKernelObjectSecurity(p $LunaItemHandle, i 1, p r4) i .r1 ?e'
  Pop $LunaItemError
  !insertmacro LunaCloseItem
  ${IfThen} $1 = 0 ${|} Goto failed ${|}
  Goto inside
  closed:
  ; Gone since it was listed: nothing to make private.
  ${If} $LunaItemError == 2
  ${OrIf} $LunaItemError == 3
    Goto done
  ${EndIf}
  failed:
  IntOp $LunaClaimFailed $LunaClaimFailed + 1
  ${If} $LunaClaimFirst == ""
    StrCpy $LunaClaimFirst $0
    StrCpy $LunaClaimError $LunaItemError
  ${EndIf}
  DetailPrint "Not made private: $0 ($LunaItemError)"
  Goto done
  inside:
  IntOp $1 $LunaItemAttributes & 0x410
  ${If} $1 = 0x10
  ${AndIf} $LunaClaimInside = 1
    ClearErrors
    FindFirst $1 $3 "$LunaItemLong\*"
    ${If} ${Errors}
      StrCpy $LunaItemError 5
      Goto failed
    ${EndIf}
    ${DoWhile} $3 != ""
      ${If} $3 != "."
      ${AndIf} $3 != ".."
        StrCpy $LunaItem "$0\$3"
        StrCpy $LunaItemPlace "$2\$3"
        Call LunaItemFits
        ${If} $LunaItemError == "long"
          IntOp $LunaClaimFailed $LunaClaimFailed + 1
          ${If} $LunaClaimFirst == ""
            StrCpy $LunaClaimFirst $LunaItem
            StrCpy $LunaClaimError "path too long"
          ${EndIf}
        ${Else}
          Call LunaClaimItem
        ${EndIf}
      ${EndIf}
      FindNext $1 $3
    ${Loop}
    FindClose $1
  ${EndIf}
  done:
  ClearErrors
  Pop $4
  Pop $3
  Pop $2
  Pop $1
  Pop $0
FunctionEnd
