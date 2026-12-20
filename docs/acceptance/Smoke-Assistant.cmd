@echo off
setlocal
pushd "%~dp0" || exit /b 1
set "FOLIOTRAIL_SMOKE_ASSISTANT=1"
set "RUST_LOG=info"
"%CD%\FolioTrail.exe" "%CD%" "%CD%" --smoke-exit-ms 3500
set "rc=%errorlevel%"
popd
if "%rc%"=="0" (echo PASS - Assistant frame presented.) else (echo FAIL - Check the log above.)
pause
exit /b %rc%
