!macro NSIS_HOOK_PREINSTALL
  nsExec::ExecToLog 'taskkill /F /IM celestial.exe'
  Delete "$LOCALAPPDATA\Celestial\celestial.exe"
  Delete "$LOCALAPPDATA\Celestial\Uninstall.exe"
  Delete "$LOCALAPPDATA\Celestial\uninstall.exe"
  Delete "$APPDATA\Microsoft\Windows\Start Menu\Programs\Celestial.lnk"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Celestial"
!macroend

!macro NSIS_HOOK_POSTINSTALL
  nsExec::ExecToLog "powershell -NoProfile -NonInteractive -WindowStyle Hidden -Command $\"foreach ($$p in @('$SMPROGRAMS\Celestial.lnk', '$DESKTOP\Celestial.lnk')) { if (Test-Path -LiteralPath $$p) { $$b = [IO.File]::ReadAllBytes($$p); if ($$b.Length -gt 21) { $$b[21] = $$b[21] -bor 32; [IO.File]::WriteAllBytes($$p, $$b) } } }$\""
!macroend
