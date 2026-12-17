!macro NSIS_HOOK_PREINSTALL
  IfFileExists "$INSTDIR\skillto-n-vibe.exe" 0 +3
    nsExec::ExecToLog '"$INSTDIR\skillto-n-vibe.exe" --stop'
    Pop $0
!macroend
!macro NSIS_HOOK_POSTINSTALL
  nsExec::ExecToLog '"$INSTDIR\skillto-n-vibe.exe" --install-user'
  Pop $0
  ${If} $0 != 0
    Abort "Unable to register skillto-n-vibe"
  ${EndIf}
!macroend
!macro NSIS_HOOK_PREUNINSTALL
  nsExec::ExecToLog '"$INSTDIR\skillto-n-vibe.exe" --uninstall'
  Pop $0
!macroend
