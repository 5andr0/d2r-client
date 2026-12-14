@echo off
setlocal DisableDelayedExpansion
set "D2R_REALM_PASSWORD="
set "D2R_REALM_GAME_PASSWORD="
if not [%2]==[] goto usage
if "%~1"=="--check" goto check
if not [%1]==[] goto usage
echo 3.4 TCP/IP. Choose Play, Host Game or Join in the game window.
call "%~dp0Play.cmd" --tcpip --d2r --shared-stash
exit /b %errorlevel%

:check
call "%~dp0Play.cmd" --check
exit /b %errorlevel%

:usage
echo Start this preset without arguments or use --check to verify the package. 1>&2
exit /b 2
