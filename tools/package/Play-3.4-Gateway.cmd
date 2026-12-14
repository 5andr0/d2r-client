@echo off
setlocal DisableDelayedExpansion
set "D2R_REALM_PASSWORD="
set "D2R_REALM_GAME_PASSWORD="
if not [%2]==[] goto usage
if "%~1"=="--check" goto check
if not [%1]==[] goto usage
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "%~dp0LocalRealm.ps1" -RealmProfile 3.4
exit /b %errorlevel%

:check
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "%~dp0LocalRealm.ps1" -RealmProfile 3.4 -Check
exit /b %errorlevel%

:usage
echo Start this preset without arguments or use --check to verify the package. 1>&2
exit /b 2
