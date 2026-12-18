!define CRS_LICENSE_DIR "${__FILEDIR__}\..\.."

!define CRS_CURSOR_SOURCE "${__FILEDIR__}\..\target\cursor-byok"

!macro NSIS_HOOK_POSTINSTALL
  SetOutPath "$INSTDIR"
  File "${CRS_LICENSE_DIR}\LICENSE"
  File "${CRS_LICENSE_DIR}\THIRD_PARTY_NOTICES.md"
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
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\THIRD_PARTY_NOTICES.md"
!macroend
