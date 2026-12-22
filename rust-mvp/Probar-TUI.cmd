@echo off
cd /d "%~dp0"
orquestrator-tui.exe --demo
if errorlevel 1 pause
