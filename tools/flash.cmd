@echo off
rem Flashes an IndieMesh radio dongle: plug the board in, double click this file.
rem It shows the board it found and asks before it overwrites anything.
rem espflash.exe and the dongle-<chip>.bin files must lie in this folder.
cd /d "%~dp0"
set CHIP=
for /f "tokens=3" %%c in ('espflash.exe board-info 2^>^&1 ^| findstr /i /c:"Chip type"') do set CHIP=%%c
if not defined CHIP (
  echo No board found. Plug it in with a data cable, hold BOOT while plugging in if it is not seen.
  pause
  exit /b 1
)
set PORT=
for /f "tokens=3" %%p in ('espflash.exe board-info 2^>^&1 ^| findstr /i /c:"Serial port"') do set PORT=%%p
echo Found: %CHIP% on %PORT%
echo.
echo This ERASES everything on this board and installs the IndieMesh radio dongle.
echo Only go on if this is the board you want to use as a dongle.
set /p OK=Type YES to continue, anything else stops: 
if /i not "%OK%"=="YES" (
  echo Stopped. Nothing was changed.
  pause
  exit /b 1
)
if not exist dongle-%CHIP%.bin (
  echo There is no firmware for %CHIP% yet. Files here:
  dir /b dongle-*.bin
  pause
  exit /b 1
)
espflash.exe write-bin --port %PORT% 0x0 dongle-%CHIP%.bin
if errorlevel 1 (
  echo Writing failed. Unplug the board, plug it in again and retry.
  pause
  exit /b 1
)
echo Done. The board restarts as an IndieMesh radio dongle.
pause
