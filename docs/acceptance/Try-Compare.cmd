@echo off
setlocal DisableDelayedExpansion
pushd "%~dp0" || exit /b 1
if not exist "FolioTrail-Demo\old\report-0001.txt" goto missing
if not exist "FolioTrail-Demo\backup\report-0001.txt" goto missing
"%CD%\FolioTrail.exe" --compare "%CD%\FolioTrail-Demo\old" "%CD%\FolioTrail-Demo\backup"
set "rc=%errorlevel%"
popd
exit /b %rc%
:missing
echo Extract the entire ZIP before launching the sample.
popd
pause
exit /b 1
