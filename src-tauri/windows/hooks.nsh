!macro NSIS_HOOK_POSTUNINSTALL
  ; The template removes the Run entry of "Start at login" but not its Task Manager switch.
  ${If} $UpdateMode <> 1
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "${PRODUCTNAME}"
  ${EndIf}
!macroend
