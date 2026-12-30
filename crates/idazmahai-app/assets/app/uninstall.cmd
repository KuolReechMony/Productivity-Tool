@echo off
rem Removes Idazmahai. Asks first whether to keep or delete your settings and your data.
"%~dp0idazmahai.exe" uninstall %*
if errorlevel 1 (
  pause
  exit /b 1
)
rem A folder that is in use can't be removed.
cd /d "%TEMP%"
del "%~dp0idazmahai.exe" "%~dp0README.md"
echo Removed the app.
pause
rem On one line, because this file is gone after it. The folder stays if anything else is in it.
(goto) 2>nul & del "%~f0" & rmdir "%~dp0" 2>nul
