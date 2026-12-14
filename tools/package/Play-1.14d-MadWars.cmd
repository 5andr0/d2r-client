@echo off
setlocal DisableDelayedExpansion
set "D2R_REALM_PASSWORD="
set "D2R_REALM_GAME_PASSWORD="
if not [%2]==[] goto usage
if "%~1"=="--check" goto check
if not [%1]==[] goto usage
rem Resolve the current MadWars Classic address only for a real launch.
set "MADWARS_ENDPOINT=https://madwars.ru/api/classic/gateway-endpoint?transport=native"
set "MADWARS_IP="
for /f "usebackq delims=" %%I in (`^""%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$ErrorActionPreference='Stop'; try { [Net.ServicePointManager]::SecurityProtocol=[Net.SecurityProtocolType]::Tls12; $r=Invoke-RestMethod -UseBasicParsing -TimeoutSec 10 -Uri $env:MADWARS_ENDPOINT; $ip=[string]$r.ipv4; $a=$null; if ($r.schema -eq 1 -and $ip -match '^[0-9]{1,3}(\.[0-9]{1,3}){3}$' -and [Net.IPAddress]::TryParse($ip,[ref]$a) -and $a.ToString() -eq $ip) { $ip } } catch { }"^"`) do set "MADWARS_IP=%%I"
if not defined MADWARS_IP (
  echo MadWars: the site did not return the realm address. Try again later.
  exit /b 1
)
echo 1.14d MadWars realm: %MADWARS_IP%
call "%~dp0Play.cmd" --server %MADWARS_IP% --in-window --require-email --registration-url https://madwars.ru/register
exit /b %errorlevel%

:check
call "%~dp0Play.cmd" --check
exit /b %errorlevel%

:usage
echo Start this preset without arguments or use --check to verify the package. 1>&2
exit /b 2
