!include "WinMessages.nsh"

!macro NSIS_HOOK_POSTINSTALL
  System::Call 'Kernel32::SetEnvironmentVariableW(w "NOD_INSTALL_DIR", w "$INSTDIR")'
  nsExec::ExecToStack `"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -WindowStyle Hidden -Command "function n([string]$$p){$$p.Trim() -replace '(?<!^|^[A-Za-z]:)\\+$$',''};$$t=$$env:NOD_INSTALL_DIR;if(!$$t -or !$$t.Trim()){exit};$$w=n $$t;$$k=[Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment',$$true);if(!$$k){exit};try{$$r=$$k.GetValue('Path','',[Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames);$$a=@();if($$r -is [string] -and $$r){$$a=@($$r.Split(';')|?{$$_.Trim()})};if(!($$a|?{[string]::Equals((n $$_),$$w,[StringComparison]::OrdinalIgnoreCase)})){$$k.SetValue('Path',(($$a+$$w)-join';'),[Microsoft.Win32.RegistryValueKind]::ExpandString)}}finally{$$k.Dispose()}"`
  Pop $0
  Pop $1
  System::Call 'Kernel32::SetEnvironmentVariableW(w "NOD_INSTALL_DIR", i 0)'
  SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=5000
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  System::Call 'Kernel32::SetEnvironmentVariableW(w "NOD_INSTALL_DIR", w "$INSTDIR")'
  nsExec::ExecToStack `"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -WindowStyle Hidden -Command "function n([string]$$p){$$p.Trim() -replace '(?<!^|^[A-Za-z]:)\\+$$',''};$$t=$$env:NOD_INSTALL_DIR;if(!$$t -or !$$t.Trim()){exit};$$w=n $$t;$$k=[Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment',$$true);if(!$$k){exit};try{$$r=$$k.GetValue('Path','',[Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames);if(!($$r -is [string]) -or !$$r){exit};$$a=@($$r.Split(';')|?{$$_.Trim()});$$b=@($$a|?{![string]::Equals((n $$_),$$w,[StringComparison]::OrdinalIgnoreCase)});if($$b.Count -ne $$a.Count){$$k.SetValue('Path',($$b -join ';'),[Microsoft.Win32.RegistryValueKind]::ExpandString)}}finally{$$k.Dispose()}"`
  Pop $0
  Pop $1
  System::Call 'Kernel32::SetEnvironmentVariableW(w "NOD_INSTALL_DIR", i 0)'
  SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=5000
!macroend
