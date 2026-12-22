!macro NSIS_HOOK_PREFINISHPAGE
  ; Tauri uses the Modern UI readme checkbox for the desktop shortcut.
  !define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED
!macroend
