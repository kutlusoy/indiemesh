@echo off
rem IndieMesh radio dongle flasher with a menu. Double click this file.
rem espflash.exe and the dongle-<chip>.bin files must lie in this folder.
cd /d "%~dp0"
title IndieMesh dongle flasher

:menu
cls
echo ==========================================
echo   IndieMesh radio dongle flasher
echo ==========================================
echo.
echo   1  Find the board and install the dongle
echo   2  Only look: which board is plugged in?
echo   3  Which chips can I install?
echo   4  Quit
echo.
echo Nothing is written before you confirm it.
echo.
choice /c 1234 /n /m "Your choice (1-4): "
if errorlevel 4 exit /b 0
if errorlevel 3 goto chips
if errorlevel 2 goto look
goto flash

:look
cls
echo Looking for a board ...
echo.
espflash.exe board-info
echo.
pause
goto menu

:chips
cls
echo Firmware in this folder:
echo.
dir /b dongle-*.bin
echo.
echo ESP32-C3 and ESP32-C6 are supported. Others are refused.
echo.
pause
goto menu

:flash
cls
set CHIP=
set PORT=
echo Looking for a board ...
for /f "tokens=3" %%c in ('espflash.exe board-info 2^>^&1 ^| findstr /i /c:"Chip type"') do set CHIP=%%c
for /f "tokens=3" %%p in ('espflash.exe board-info 2^>^&1 ^| findstr /i /c:"Serial port"') do set PORT=%%p
if not defined CHIP (
  echo.
  echo No board found.
  echo - Use a USB cable that carries data, not only power.
  echo - Hold the BOOT button while plugging the board in, then try again.
  echo.
  pause
  goto menu
)
if not exist dongle-%CHIP%.bin (
  echo.
  echo Found %CHIP%, but there is no firmware for it yet.
  echo.
  pause
  goto menu
)
echo.
echo Found: %CHIP% on %PORT%
echo.
echo This ERASES everything on this board and installs the IndieMesh radio dongle.
echo Only go on if this is the board you want to use as a dongle.
echo.
choice /c YN /n /m "Install now? (Y = yes, N = no): "
if errorlevel 2 (
  echo.
  echo Stopped. Nothing was changed.
  echo.
  pause
  goto menu
)
echo.
espflash.exe write-bin --port %PORT% 0x0 dongle-%CHIP%.bin
if errorlevel 1 (
  echo.
  echo Writing failed. Unplug the board, plug it in again and retry.
) else (
  echo.
  echo Done. The board restarts as an IndieMesh radio dongle.
)
echo.
pause
goto menu
