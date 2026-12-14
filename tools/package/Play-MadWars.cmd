@echo off
rem Play on the MadWars Classic realm (Diablo II LoD 1.14d, PvPGN). Like the MadWars launcher, the realm address is
rem looked up at every start from https://madwars.ru/api/classic/gateway-endpoint?transport=native
rem ({"schema":1,"ipv4":"..."}); without an answer the start stops. Arguments go to Play.cmd (Play.cmd --help).
setlocal DisableDelayedExpansion
set "MADWARS_ENDPOINT=https://madwars.ru/api/classic/gateway-endpoint?transport=native"
set "MADWARS_IP="
for /f "usebackq delims=" %%I in (`powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$ErrorActionPreference='Stop'; try { [Net.ServicePointManager]::SecurityProtocol=[Net.SecurityProtocolType]::Tls12; $r=Invoke-RestMethod -UseBasicParsing -TimeoutSec 10 -Uri $env:MADWARS_ENDPOINT; $ip=[string]$r.ipv4; $a=$null; if ($r.schema -eq 1 -and $ip -match '^[0-9]{1,3}(\.[0-9]{1,3}){3}$' -and [Net.IPAddress]::TryParse($ip,[ref]$a) -and $a.ToString() -eq $ip) { $ip } } catch { }"`) do set "MADWARS_IP=%%I"
if not defined MADWARS_IP (
  echo MadWars: the site did not return the realm address. Try again later.
  exit /b 1
)
echo MadWars realm: %MADWARS_IP%
call "%~dp0Play.cmd" --server %MADWARS_IP% %*
exit /b %errorlevel%
