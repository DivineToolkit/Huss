; Installer hooks (tauri.conf.json bundle.windows.nsis.installerHooks).
;
; Moving from Huss 1.x (Electron, electron-builder per-user NSIS) to 2.x:
;   - 1.x's updater (electron-updater 6.8) runs this installer as  `--updated /S [--force-run] "/D=<1.x folder>"`.
;     Node quotes the /D= argument when the folder has a space, and NSIS then ignores it, so PREINSTALL puts 2.x into
;     1.x's folder itself (read from 1.x's registry key) when `--updated` is given and 2.x is not installed yet.
;     Tauri's own section writes 2.x over it (huss.exe replaces Huss.exe) and makes its own uninstall entry. The
;     shortcuts stay as the user left them: they already open Huss.exe in that folder, and none is added.
;   - this hook then removes what is left of 1.x: the Electron files, 1.x's uninstall entry and its registry key, and
;     points any 1.x shortcut that would still open the old Huss.exe (a taskbar pin, a desktop shortcut the user did
;     not let the installer recreate) at 2.x, icon and "Start in" folder included.
;   - `--force-run` (1.x's "Restart to update") starts 2.x again; Tauri itself only knows /R.
; A 2.x installer run by hand offers 1.x's folder (the user can pick another). Put elsewhere, it does the same, and
; leaves 1.x alone while it runs.
;
; "Delete the application data" in the uninstaller also removes Huss's settings and caches (Tauri only knows the
; com.oldeeey.huss folder). The After Effects Templates folder and saved exports are never touched.
;
; HUSS_OLD_GUID is electron-builder's id for appId com.oldeeey.huss (a UUID v5). Only HKCU is looked at: 1.x was
; always installed per user. The keys, shortcut folders and data folders can be defined before this file is included (the
; installer test points them at scratch places).

!ifndef HUSS_OLD_GUID
  !define HUSS_OLD_GUID "f03b3876-51c1-5d4d-b3df-ae6b89e67c1f"
!endif
!define /ifndef HUSS_OLD_UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${HUSS_OLD_GUID}"
!define /ifndef HUSS_OLD_KEY "Software\${HUSS_OLD_GUID}"
!define /ifndef HUSS_DESKTOP "$DESKTOP"
!define /ifndef HUSS_STARTMENU "$SMPROGRAMS"
!define /ifndef HUSS_TASKBAR "$APPDATA\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"
!define /ifndef HUSS_DATA_ROAMING "$APPDATA\SkinShot Studio"
!define /ifndef HUSS_DATA_LOCAL "$LOCALAPPDATA\SkinShot Studio"

!define MUI_CUSTOMFUNCTION_GUIINIT HussGuiInit

Var HussOldDir

; SetShortcutTarget only changes the target: the icon and the "Start in" folder still name 1.x's folder, which is about
; to go (a blank icon on the taskbar). An icon the user picked is kept. Uses $0-$3.
!macro HussMoveShortcut lnk old new newdir
  !insertmacro ComHlpr_CreateInProcInstance ${CLSID_ShellLink} ${IID_IShellLink} r0 ""
  ${If} $0 P<> 0
    ${IUnknown::QueryInterface} $0 '("${IID_IPersistFile}",.r1)'
    ${If} $1 P<> 0
      Push "${lnk}"
      ${IPersistFile::Load} $1 '(s, ${STGM_READWRITE})'
      Push "${new}"
      ${IShellLink::SetPath} $0 '(s)'
      StrCpy $2 ""
      ${IShellLink::GetIconLocation} $0 '(.r2, ${MAX_PATH}, .r3)'
      ${If} $2 == "${old}"
        Push "${new}"
        ${IShellLink::SetIconLocation} $0 '(s, 0)'
      ${EndIf}
      Push "${newdir}"
      ${IShellLink::SetWorkingDirectory} $0 '(s)'
      Push "${lnk}"
      ${IPersistFile::Save} $1 '(s,1)'
      ${IUnknown::Release} $1 ""
    ${EndIf}
    ${IUnknown::Release} $0 ""
  ${EndIf}
!macroend

; A 1.x shortcut that opens `old` is made to open `new` (in the folder `newdir`).
!macro HussRetarget lnk old new newdir
  ${If} ${FileExists} "${lnk}"
    !insertmacro IsShortcutTarget "${lnk}" "${old}"
    Pop $0
    ${If} $0 = 1
      !insertmacro HussMoveShortcut "${lnk}" "${old}" "${new}" "${newdir}"
    ${EndIf}
  ${EndIf}
!macroend

; $HussOldDir = 1.x's folder, "" when 1.x is not installed. Uses $R0 and $R1.
!macro HussFindOld
  StrCpy $HussOldDir ""
  ReadRegStr $HussOldDir HKCU "${HUSS_OLD_KEY}" "InstallLocation"
  ${If} $HussOldDir == ""
    ; older entries only have the uninstaller's path: "<folder>\Uninstall Huss.exe" /currentuser
    ReadRegStr $R0 HKCU "${HUSS_OLD_UNINSTKEY}" "UninstallString"
    ${If} $R0 != ""
      StrCpy $R1 $R0 "" 1
      ${WordFind} $R1 '"' "+1" $R1
      ${GetParent} $R1 $HussOldDir
    ${EndIf}
  ${EndIf}
  ${If} $HussOldDir != ""
  ${AndIfNot} ${FileExists} "$HussOldDir\Uninstall ${PRODUCTNAME}.exe"
    StrCpy $HussOldDir "" ; a stale entry: nothing of 1.x is there
  ${EndIf}
!macroend

; Template code that is outside of any section or function: the only hook where a function can use ${PRODUCTNAME}.
!macro NSIS_HOOK_PREFINISHPAGE
  ; Run by hand with 1.x installed and 2.x not yet: the folder page starts at 1.x's folder, so every shortcut to it
  ; (also ones kept in other places than the three above) opens 2.x.
  Function HussGuiInit
    ${If} $CmdLineInstallDir == ""
      ReadRegStr $R0 SHCTX "${UNINSTKEY}" "UninstallString"
      ${If} $R0 == ""
        !insertmacro HussFindOld
        ${If} $HussOldDir != ""
          StrCpy $INSTDIR $HussOldDir
        ${EndIf}
      ${EndIf}
    ${EndIf}
  FunctionEnd
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro HussFindOld

  ; ---- 1.x's updater: 2.x goes where 1.x is ----
  ClearErrors
  ${GetOptions} $InstallerArgs "--updated" $R0
  ${IfNot} ${Errors}
  ${AndIf} $HussOldDir != ""
    StrCpy $NoShortcutMode 1 ; an update: shortcuts the user removed or moved do not come back
    ReadRegStr $R0 SHCTX "${UNINSTKEY}" "UninstallString"
    ${If} $R0 == ""
    ${AndIf} $INSTDIR != $HussOldDir
      SetOutPath $TEMP
      RMDir $INSTDIR ; the default folder Tauri's section just made, when empty
      StrCpy $INSTDIR $HussOldDir
      SetOutPath $INSTDIR
    ${EndIf}
  ${EndIf}

  ${If} $HussOldDir == ""
  ${AndIf} ${FileExists} "$INSTDIR\Uninstall ${PRODUCTNAME}.exe"
    ; no registry entry left, but 2.x went into a 1.x folder
    StrCpy $HussOldDir $INSTDIR
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; ---- 1.x left behind ----
  ${If} $HussOldDir != ""
    ; only a folder that holds 1.x's own uninstaller is touched
    ${If} ${FileExists} "$HussOldDir\Uninstall ${PRODUCTNAME}.exe"
      StrCpy $R2 1 ; 1 = clean up
      ${If} $HussOldDir != $INSTDIR
      ${OrIf} "${PRODUCTNAME}.exe" != "${MAINBINARYNAME}.exe"
        ; 1.x's exe goes first (in the shared folder only when 2.x's has another name); when it cannot be deleted
        ; (1.x is running) nothing is removed
        Delete "$HussOldDir\${PRODUCTNAME}.exe"
        ${If} ${FileExists} "$HussOldDir\${PRODUCTNAME}.exe"
          StrCpy $R2 0
        ${EndIf}
      ${EndIf}
      ${If} $R2 = 1
        ; Electron's files (in the shared folder, huss.exe is 2.x's and stays)
        Delete "$HussOldDir\Uninstall ${PRODUCTNAME}.exe"
        Delete "$HussOldDir\uninstallerIcon.ico"
        Delete "$HussOldDir\LICENSE.electron.txt"
        Delete "$HussOldDir\LICENSES.chromium.html"
        Delete "$HussOldDir\chrome_100_percent.pak"
        Delete "$HussOldDir\chrome_200_percent.pak"
        Delete "$HussOldDir\resources.pak"
        Delete "$HussOldDir\icudtl.dat"
        Delete "$HussOldDir\snapshot_blob.bin"
        Delete "$HussOldDir\v8_context_snapshot.bin"
        Delete "$HussOldDir\d3dcompiler_47.dll"
        Delete "$HussOldDir\dxcompiler.dll"
        Delete "$HussOldDir\dxil.dll"
        Delete "$HussOldDir\ffmpeg.dll"
        Delete "$HussOldDir\libEGL.dll"
        Delete "$HussOldDir\libGLESv2.dll"
        Delete "$HussOldDir\vk_swiftshader.dll"
        Delete "$HussOldDir\vk_swiftshader_icd.json"
        Delete "$HussOldDir\vulkan-1.dll"
        RMDir /r "$HussOldDir\locales"
        RMDir /r "$HussOldDir\resources"
        ${If} $HussOldDir != $INSTDIR
          RMDir "$HussOldDir" ; only when nothing else is in it
        ${EndIf}
        DeleteRegKey HKCU "${HUSS_OLD_UNINSTKEY}"
        DeleteRegKey HKCU "${HUSS_OLD_KEY}"
      ${EndIf}
    ${EndIf}
    ; shortcuts that still open 1.x's exe open 2.x
    !insertmacro HussRetarget "${HUSS_DESKTOP}\${PRODUCTNAME}.lnk" "$HussOldDir\${PRODUCTNAME}.exe" "$INSTDIR\${MAINBINARYNAME}.exe" "$INSTDIR"
    !insertmacro HussRetarget "${HUSS_STARTMENU}\${PRODUCTNAME}.lnk" "$HussOldDir\${PRODUCTNAME}.exe" "$INSTDIR\${MAINBINARYNAME}.exe" "$INSTDIR"
    !insertmacro HussRetarget "${HUSS_TASKBAR}\${PRODUCTNAME}.lnk" "$HussOldDir\${PRODUCTNAME}.exe" "$INSTDIR\${MAINBINARYNAME}.exe" "$INSTDIR"
  ${EndIf}

  ; ---- 1.x's "Restart to update" ----
  ClearErrors
  ${GetOptions} $InstallerArgs "--force-run" $R0
  ${IfNot} ${Errors}
    nsis_tauri_utils::RunAsUser "$INSTDIR\${MAINBINARYNAME}.exe" ""
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    ; what Huss itself wrote, by name. Templates\ (After Effects projects) and exports\ are the user's work.
    RMDir /r "${HUSS_DATA_ROAMING}\settings"
    Delete "${HUSS_DATA_ROAMING}\crash.log"
    ReadRegStr $R0 HKCU "${HUSS_OLD_KEY}" "InstallLocation"
    ${If} $R0 == "" ; a 1.x still installed next to 2.x keeps what both use
      RMDir /r "${HUSS_DATA_ROAMING}\Local Storage" ; 1.x's settings: they would be imported again
      Delete "${HUSS_DATA_ROAMING}\deadlock-live.json"
      Delete "${HUSS_DATA_ROAMING}\paths.json"
    ${EndIf}
    RMDir "${HUSS_DATA_ROAMING}" ; only when nothing else is in it
    RMDir /r "${HUSS_DATA_LOCAL}\resume"
    RMDir /r "${HUSS_DATA_LOCAL}\thumb"
    RMDir /r "${HUSS_DATA_LOCAL}\deadlock"
    RMDir /r "${HUSS_DATA_LOCAL}\tools"
    RMDir "${HUSS_DATA_LOCAL}"
  ${EndIf}
!macroend
