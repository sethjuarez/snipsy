; Snipsy NSIS installer hooks (bundle.windows.nsis.installerHooks).
; Puts the install folder, which holds snipsy-cli.exe, on the current user's
; PATH after install and takes it off after uninstall. The PATH edit runs in
; PowerShell (user-path.ps1 next to this file) because NSIS strings are capped
; at 1024 characters and would truncate a long PATH. Failures are logged, never
; fatal: the CLI still works by full path.

; Capture this file's folder at include time; inside a macro __FILEDIR__ would
; point at Tauri's generated installer folder instead.
!define SNIPSY_HOOKS_DIR "${__FILEDIR__}"

!macro SNIPSY_USER_PATH MODE
  Push $0
  InitPluginsDir
  File "/oname=$PLUGINSDIR\snipsy-user-path.ps1" "${SNIPSY_HOOKS_DIR}\user-path.ps1"
  System::Call 'kernel32::SetEnvironmentVariable(t "SNIPSY_PATH_DIR", t "$INSTDIR")'
  nsExec::ExecToLog '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\snipsy-user-path.ps1" ${MODE}'
  Pop $0
  ${If} $0 != 0
    DetailPrint "Snipsy: could not ${MODE} $INSTDIR on your user PATH (exit $0). Run snipsy-cli from $INSTDIR instead."
  ${EndIf}
  Delete "$PLUGINSDIR\snipsy-user-path.ps1"
  Pop $0
  ; Tell Explorer and other listeners that the environment changed, so new
  ; terminals see the PATH without signing out. WM_SETTINGCHANGE = 0x1A.
  SendMessage ${HWND_BROADCAST} 0x1A 0 "STR:Environment" /TIMEOUT=5000
!macroend

!macro NSIS_HOOK_POSTINSTALL
  !insertmacro SNIPSY_USER_PATH add
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  !insertmacro SNIPSY_USER_PATH remove
!macroend