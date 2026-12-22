@echo off
cd /d "%~dp0"
orquestrator-rust.exe --demo
if errorlevel 1 pause
