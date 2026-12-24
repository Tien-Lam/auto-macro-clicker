@echo off
rem Runs the whole trial. Leave the mouse and keyboard alone until it says done.
cd /d "%~dp0"
amc-stop-bar-prototype.exe auto native results > results-native.txt 2>&1
amc-stop-bar-prototype.exe auto webview results > results-webview.txt 2>&1
type results-native.txt results-webview.txt
echo.
echo Done. The results are in this folder.
pause
