@echo off
rem View Bar YouTube: "youtubebar" opens it, "youtubebar off" closes it
set "how="
if /i "%~1"=="off" set "how=--close"
start "" "%LOCALAPPDATA%\WinRust\youtube-widget\view-bar-youtube.exe" %how%
