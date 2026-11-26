@echo off
setlocal EnableExtensions DisableDelayedExpansion
pushd "%~dp0" || exit /b 1
set "game_cargo=cargo.exe"
if exist "prepared\pack_id.rs" (
    set "game_cargo=%CD%\toolchain\bin\cargo.exe"
    set "RUSTC=%CD%\toolchain\bin\rustc.exe"
    set "PATH=%CD%\toolchain\bin;%PATH%"
    set "CARGO_HOME=%CD%\cargo-home"
    set "CARGO_TARGET_DIR=%CD%\target"
    set "CARGO_NET_OFFLINE=true"
)
"%game_cargo%" run --locked --bin clannad-remake -- %*
set "launch_status=%errorlevel%"
popd
if not "%launch_status%"=="0" if "%~1"=="" pause
exit /b %launch_status%
