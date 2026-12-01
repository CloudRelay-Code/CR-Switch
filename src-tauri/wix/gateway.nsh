!define CR_GATEWAY_SOURCE "${__FILEDIR__}\..\target\cr-code-bundle"

!macro NSIS_HOOK_POSTINSTALL
  SetOutPath "$INSTDIR\gateway"
  File "${CR_GATEWAY_SOURCE}\cr-code.exe"
  File "${CR_GATEWAY_SOURCE}\LICENSE"
  File "${CR_GATEWAY_SOURCE}\NOTICE.md"
  File "${CR_GATEWAY_SOURCE}\source.json"
  SetOutPath "$INSTDIR"
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  Delete "$INSTDIR\gateway\cr-code.exe"
  Delete "$INSTDIR\gateway\LICENSE"
  Delete "$INSTDIR\gateway\NOTICE.md"
  Delete "$INSTDIR\gateway\source.json"
  RMDir "$INSTDIR\gateway"
!macroend
