@echo off
setlocal DisableDelayedExpansion
set "D2R_CLIENT_CHECKED_WINDOW=1"
if "%~1"=="" goto default
"%~dp0d2r-realm.exe" launch %*
exit /b %errorlevel%

:default
rem Only an absent first argument selects the default. Reject an explicit empty argument.
if not [%1]==[] exit /b 1
"%~dp0d2r-realm.exe" launch --tcpip
exit /b %errorlevel%
