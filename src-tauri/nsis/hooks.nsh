; Panom Windows FAZ-15 NSIS Installer & Uninstaller Hooks
!macro PANOM_STOP_RUNNING_PROCESS
  nsExec::ExecToStack 'taskkill /IM panom-windows.exe'
  Pop $0
  Pop $1
  ${If} $0 == 0
    Sleep 800
  ${EndIf}
  nsExec::ExecToStack 'taskkill /IM panom-windows.exe /F'
  Pop $0
  Pop $1
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro PANOM_STOP_RUNNING_PROCESS
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro PANOM_STOP_RUNNING_PROCESS
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "PanomWindows"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "PanomWindows"
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  MessageBox MB_YESNO|MB_ICONQUESTION "Yerel şifreli Panom veritabanını (panom.db, kasa, notlar ve yedekler) da kalıcı olarak silmek istiyor musunuz? (Hayır seçilirse verileriniz korunur.)" IDNO skip_purge_db
    RMDir /r "$LOCALAPPDATA\PanomWindows"
    RMDir /r "$APPDATA\PanomWindows"
  skip_purge_db:
!macroend
