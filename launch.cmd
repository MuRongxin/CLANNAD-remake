@echo off
setlocal EnableExtensions DisableDelayedExpansion
pushd "%~dp0" || exit /b 1
cargo.exe run --locked --bin clannad-remake -- %*
set "launch_status=%errorlevel%"
popd
if not "%launch_status%"=="0" if "%~1"=="" pause
exit /b %launch_status%
