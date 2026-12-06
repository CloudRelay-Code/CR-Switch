!define CR_GATEWAY_SOURCE "${__FILEDIR__}\..\target\cr-code-bundle"

!define CRS_CURSOR_SOURCE "${__FILEDIR__}\..\target\cursor-byok"

!macro NSIS_HOOK_POSTINSTALL
  SetOutPath "$INSTDIR\gateway"
  File "${CR_GATEWAY_SOURCE}\cr-code.exe"
  File "${CR_GATEWAY_SOURCE}\LICENSE"
  File "${CR_GATEWAY_SOURCE}\NOTICE.md"
  File "${CR_GATEWAY_SOURCE}\source.json"
  SetOutPath "$INSTDIR\cursor-byok"
  File "${CRS_CURSOR_SOURCE}\crs-cursor.exe"
  File "${CRS_CURSOR_SOURCE}\THIRD_PARTY_NOTICES.md"
  File "${CRS_CURSOR_SOURCE}\build.json"
  SetOutPath "$INSTDIR"
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  Delete "$INSTDIR\cursor-byok\crs-cursor.exe"
  Delete "$INSTDIR\cursor-byok\THIRD_PARTY_NOTICES.md"
  Delete "$INSTDIR\cursor-byok\build.json"
  RMDir "$INSTDIR\cursor-byok"
  Delete "$INSTDIR\gateway\cr-code.exe"
  Delete "$INSTDIR\gateway\LICENSE"
  Delete "$INSTDIR\gateway\NOTICE.md"
  Delete "$INSTDIR\gateway\source.json"
  RMDir "$INSTDIR\gateway"
!macroend
