@echo off
rem Play on the Asgard PvP realm (asgardpvp.com, Diablo II LoD 1.14d). The address is the realm entry of the Asgard
rem gateway registry file ("Diablo II Battle.net gateways": bnet.minimoo.eu, time zone 8, "Asgardpvp.com"); nothing is
rem written to the registry. Arguments go to Play.cmd (Play.cmd --help).
setlocal DisableDelayedExpansion
echo Asgard realm: bnet.minimoo.eu
call "%~dp0Play.cmd" --server bnet.minimoo.eu %*
exit /b %errorlevel%
