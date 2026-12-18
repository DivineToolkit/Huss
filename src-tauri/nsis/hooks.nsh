; Installer hooks (tauri.conf.json bundle.windows.nsis.installerHooks).
;
; Moving from Huss 1.x (Electron, electron-builder per-user NSIS) to 2.x:
;   - 1.x's updater (electron-updater 6.8) runs this installer as  `--updated /S [--force-run] "/D=<1.x folder>"`.
;     Node quotes the /D= argument when the folder has a space, and NSIS then ignores it, so PREINSTALL puts 2.x into
;     1.x's folder itself (read from 1.x's registry key) when `--updated` is given and 2.x is not installed yet.
;     Tauri's own section writes 2.x over it (huss.exe replaces Huss.exe) and makes its own uninstall entry and
;     shortcuts (same names, so the desktop/Start menu "Huss" shortcuts now open 2.x).
;   - this hook then removes what is left of 1.x: the Electron files, 1.x's uninstall entry and its registry key, and
;     points any 1.x shortcut that would still open the old Huss.exe (a taskbar pin, a desktop shortcut the user did
;     not let the installer recreate) at 2.x.
;   - `--force-run` (1.x's "Restart to update") starts 2.x again; Tauri itself only knows /R.
; A 2.x installer run by hand while 1.x is installed elsewhere does the same, and leaves 1.x alone while it runs.
;
; HUSS_OLD_GUID is electron-builder's id for appId com.oldeeey.huss (a UUID v5). Only HKCU is looked at: 1.x was
; always installed per user. The keys and shortcut folders can be defined before this file is included (the hook test
; points them at scratch places).

!ifndef HUSS_OLD_GUID
  !define HUSS_OLD_GUID "f03b3876-51c1-5d4d-b3df-ae6b89e67c1f"
!endif
!define /ifndef HUSS_OLD_UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${HUSS_OLD_GUID}"
!define /ifndef HUSS_OLD_KEY "Software\${HUSS_OLD_GUID}"
!define /ifndef HUSS_DESKTOP "$DESKTOP"
!define /ifndef HUSS_STARTMENU "$SMPROGRAMS"
!define /ifndef HUSS_TASKBAR "$APPDATA\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"

Var HussOldDir

; A 1.x shortcut that opens `old` is made to open `new`.
!macro HussRetarget lnk old new
  ${If} ${FileExists} "${lnk}"
    !insertmacro IsShortcutTarget "${lnk}" "${old}"
    Pop $0
    ${If} $0 = 1
      !insertmacro SetShortcutTarget "${lnk}" "${new}"
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREINSTALL
  ; ---- where 1.x is ----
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

  ; ---- 1.x's updater: 2.x goes where 1.x is ----
  ClearErrors
  ${GetOptions} $InstallerArgs "--updated" $R0
  ${IfNot} ${Errors}
  ${AndIf} $HussOldDir != ""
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
    !insertmacro HussRetarget "${HUSS_DESKTOP}\${PRODUCTNAME}.lnk" "$HussOldDir\${PRODUCTNAME}.exe" "$INSTDIR\${MAINBINARYNAME}.exe"
    !insertmacro HussRetarget "${HUSS_STARTMENU}\${PRODUCTNAME}.lnk" "$HussOldDir\${PRODUCTNAME}.exe" "$INSTDIR\${MAINBINARYNAME}.exe"
    !insertmacro HussRetarget "${HUSS_TASKBAR}\${PRODUCTNAME}.lnk" "$HussOldDir\${PRODUCTNAME}.exe" "$INSTDIR\${MAINBINARYNAME}.exe"
  ${EndIf}

  ; ---- 1.x's "Restart to update" ----
  ClearErrors
  ${GetOptions} $InstallerArgs "--force-run" $R0
  ${IfNot} ${Errors}
    nsis_tauri_utils::RunAsUser "$INSTDIR\${MAINBINARYNAME}.exe" ""
  ${EndIf}
!macroend
