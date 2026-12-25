@echo off
rem IndieMesh board flasher with a menu. Double click this file.
rem Folder layout: espflash\windows-x86_64\espflash.exe (or espflash.exe on the PATH), images\relay-<chip>.bin and
rem images\dongle-<chip>.bin. See README.txt. For a standalone board, relay-config.bin (made from relay.conf by relay_config.py) is written too.
cd /d "%~dp0"
set EF=espflash\windows-x86_64\espflash.exe
if not exist "%EF%" set EF=espflash.exe
set IMG=images\
if not exist images\nul set IMG=
title IndieMesh board flasher

:menu
cls
echo ==========================================
echo   IndieMesh board flasher
echo ==========================================
echo.
echo   1  Find the board and install it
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
"%EF%" board-info
echo.
pause
goto menu

:chips
cls
echo Firmware in this folder:
echo.
dir /b %IMG%relay-*.bin %IMG%dongle-*.bin
echo.
echo A board whose chip has no file here is refused.
echo.
pause
goto menu

:flash
cls
echo What should the board be?
echo.
echo   A  standalone: a node on its own, relays for others, needs no PC or phone
echo   B  antenna: a radio for another system (PC or phone over USB)
echo.
choice /c AB /n /m "Your choice (A or B): "
if errorlevel 2 (set KIND=dongle& set WHAT=an IndieMesh antenna) else (set KIND=relay& set WHAT=a standalone IndieMesh node)
cls
set CHIP=
set PORT=
echo Looking for a board ...
for /f "tokens=3" %%c in ('"%EF%" board-info 2^>^&1 ^| findstr /i /c:"Chip type"') do set CHIP=%%c
for /f "tokens=3" %%p in ('"%EF%" board-info 2^>^&1 ^| findstr /i /c:"Serial port"') do set PORT=%%p
if not defined CHIP (
  echo.
  echo No board found.
  echo - Use a USB cable that carries data, not only power.
  echo - Hold the BOOT button while plugging the board in, then try again.
  echo.
  pause
  goto menu
)
set FLASHMB=
for /f "tokens=3" %%s in ('"%EF%" board-info 2^>^&1 ^| findstr /i /c:"Flash size"') do set FLASHMB=%%s
if %KIND%==relay if "%FLASHMB%"=="2MB" (
  echo.
  echo This board has 2 MB of flash. A standalone node needs 4 MB. Use it as an antenna.
  echo.
  pause
  goto menu
)
if not exist %IMG%%KIND%-%CHIP%.bin (
  echo.
  echo Found %CHIP%, but there is no firmware for it yet.
  echo.
  pause
  goto menu
)
echo.
echo Found: %CHIP% on %PORT%
echo.
echo This ERASES everything on this board and installs %WHAT%.
echo Only go on if this is the board you want to use for that.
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
if %KIND%==relay if exist relay.conf (
  python relay_config.py relay.conf -o relay-config.bin
  if errorlevel 1 (
    echo.
    echo relay.conf has a mistake or Python is not installed. Nothing was written.
    echo.
    pause
    goto menu
  )
)
"%EF%" write-bin --port %PORT% 0x0 %IMG%%KIND%-%CHIP%.bin
if errorlevel 1 (
  echo.
  echo Writing failed. Unplug the board, plug it in again and retry.
  goto end
)
if %KIND%==relay if exist relay-config.bin (
  echo Writing the settings ...
  "%EF%" write-bin --port %PORT% 0xB000 relay-config.bin
)
echo.
echo Done. The board restarts as %WHAT%.
:end
echo.
pause
goto menu
