@echo off
rem The TCP/IP game without a realm: the window lists the characters saved on this PC. Play (private) and Host Game
rem (public, the toggle beside the button) start the d2-server.exe of this package; Join connects to a host by
rem address (host[:port], default port 4000). Arguments go to Play.cmd (Play.cmd --help).
setlocal DisableDelayedExpansion
echo TCP/IP game (no realm)
call "%~dp0Play.cmd" --tcpip %*
exit /b %errorlevel%
