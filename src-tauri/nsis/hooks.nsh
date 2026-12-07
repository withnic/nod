!include "WinMessages.nsh"

!macro NSIS_HOOK_POSTINSTALL
  System::Call 'Kernel32::SetEnvironmentVariableW(w "NOD_INSTALL_DIR", w "$INSTDIR")'
  nsExec::ExecToStack `"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -WindowStyle Hidden -Command "function Norm([string]$$p) { $$s = $$p.Trim(); while ($$s.Length -gt 1 -and $$s.EndsWith('\') -and $$s -notmatch '^[A-Za-z]:\\$$') { $$s = $$s.Substring(0, $$s.Length - 1) }; return $$s }; $$target = $$env:NOD_INSTALL_DIR; if ([string]::IsNullOrWhiteSpace($$target)) { exit 0 }; $$want = Norm $$target; $$key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $$true); if ($$null -eq $$key) { exit 0 }; try { $$raw = $$key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames); $$parts = @(); if ($$raw -is [string] -and $$raw.Length -gt 0) { $$parts = @($$raw.Split(';') | Where-Object { -not [string]::IsNullOrWhiteSpace($$_) }) }; $$exists = $$false; foreach ($$entry in $$parts) { if ([string]::Equals((Norm $$entry), $$want, [System.StringComparison]::OrdinalIgnoreCase)) { $$exists = $$true; break } }; if (-not $$exists) { $$updated = ($$parts + @($$want)) -join ';'; $$key.SetValue('Path', $$updated, [Microsoft.Win32.RegistryValueKind]::ExpandString) } } finally { $$key.Dispose() }"`
  Pop $0
  Pop $1
  System::Call 'Kernel32::SetEnvironmentVariableW(w "NOD_INSTALL_DIR", i 0)'
  SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=5000
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  System::Call 'Kernel32::SetEnvironmentVariableW(w "NOD_INSTALL_DIR", w "$INSTDIR")'
  nsExec::ExecToStack `"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -WindowStyle Hidden -Command "function Norm([string]$$p) { $$s = $$p.Trim(); while ($$s.Length -gt 1 -and $$s.EndsWith('\') -and $$s -notmatch '^[A-Za-z]:\\$$') { $$s = $$s.Substring(0, $$s.Length - 1) }; return $$s }; $$target = $$env:NOD_INSTALL_DIR; if ([string]::IsNullOrWhiteSpace($$target)) { exit 0 }; $$want = Norm $$target; $$key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $$true); if ($$null -eq $$key) { exit 0 }; try { $$raw = $$key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames); if (-not ($$raw -is [string]) -or $$raw.Length -eq 0) { exit 0 }; $$parts = @($$raw.Split(';') | Where-Object { -not [string]::IsNullOrWhiteSpace($$_) }); $$kept = @($$parts | Where-Object { -not [string]::Equals((Norm $$_), $$want, [System.StringComparison]::OrdinalIgnoreCase) }); if ($$kept.Count -ne $$parts.Count) { $$updated = $$kept -join ';'; $$key.SetValue('Path', $$updated, [Microsoft.Win32.RegistryValueKind]::ExpandString) } } finally { $$key.Dispose() }"`
  Pop $0
  Pop $1
  System::Call 'Kernel32::SetEnvironmentVariableW(w "NOD_INSTALL_DIR", i 0)'
  SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=5000
!macroend
