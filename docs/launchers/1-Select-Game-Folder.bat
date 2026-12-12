@echo off
setlocal
title Larp - Step 1: Select Game Folder
set "LARP_ROOT=%~dp0"
if "%LARP_ROOT:~-1%"=="\" set "LARP_ROOT=%LARP_ROOT:~0,-1%"

echo ====================================================================
echo  STEP 1: Select the game executable
echo ====================================================================
echo.
powershell.exe -NoProfile -ExecutionPolicy Bypass -STA -Command "Add-Type -AssemblyName System.Windows.Forms; $dlg = New-Object System.Windows.Forms.OpenFileDialog; $dlg.Title = 'Select the game executable'; $dlg.Filter = 'Executable files (*.exe)|*.exe'; $dlg.CheckFileExists = $true; if ($dlg.ShowDialog() -ne 'OK') { exit 2 }; [IO.File]::WriteAllText((Join-Path $env:LARP_ROOT 'game-exe.txt'), $dlg.FileName + [Environment]::NewLine, [Text.UTF8Encoding]::new($false)); Write-Host ('OK! Saved game executable: ' + $dlg.FileName)"
if errorlevel 1 (
    echo.
    echo You can also create game-exe.txt manually in this folder with the full path to the game executable.
)
echo.
pause