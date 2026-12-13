@echo off
setlocal EnableDelayedExpansion
set "MT_BATCH_LAUNCH=0"
set "MT_CMD=!CMDCMDLINE!"
if defined MT_CMD (
    set "MT_CHECK=!MT_CMD: /c=!"
    if not "!MT_CHECK!"=="!MT_CMD!" set "MT_BATCH_LAUNCH=1"
)
powershell.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\build.ps1" %*
exit /b %ERRORLEVEL%
