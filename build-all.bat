@echo off
rem Build both processors: PIC16F1938 (XC8) and ESP32 (Rust / ESP-IDF).
rem Usage: build-all.bat          release builds
rem        build-all.bat clean    clean, then build
setlocal
cd /d "%~dp0"

if /i "%~1"=="clean" (
    echo === Cleaning ===
    powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0pic\build.ps1" -Clean
    if exist "D:\atu-tgt" rmdir /s /q "D:\atu-tgt"
)

echo.
echo === PIC16F1938 (XC8) ===
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0pic\build.ps1"
if errorlevel 1 goto :fail_pic

echo.
echo === ESP32 (Rust) ===
rem export-esp.ps1 (written by espup) sets up the Xtensa toolchain for this shell
powershell -NoProfile -ExecutionPolicy Bypass -Command ^
  "$env:Path = [Environment]::GetEnvironmentVariable('Path','Machine') + ';' + [Environment]::GetEnvironmentVariable('Path','User');" ^
  "if (Test-Path \"$env:USERPROFILE\export-esp.ps1\") { . \"$env:USERPROFILE\export-esp.ps1\" };" ^
  "Set-Location '%~dp0esp32'; cargo build --release; if ($LASTEXITCODE) { exit $LASTEXITCODE };" ^
  "espflash save-image --chip esp32 D:\atu-tgt\xtensa-esp32-espidf\release\atu100-esp32 D:\atu-tgt\atu100-esp32.bin; exit $LASTEXITCODE"
if errorlevel 1 goto :fail_esp

echo.
echo === Done ===
echo PIC   hex : %~dp0pic\build\ATU100-ESP32.hex
echo PIC   elf : %~dp0pic\build\ATU100-ESP32.elf
echo ESP32 elf : D:\atu-tgt\xtensa-esp32-espidf\release\atu100-esp32
echo ESP32 bin : D:\atu-tgt\atu100-esp32.bin
copy  D:\Users\Larry\Documents\VSCode_Projects\ATU100-ESP32\pic\build\ATU100-ESP32.hex D:\atu-tgt
copy D:\Users\Larry\Documents\VSCode_Projects\ATU100-ESP32\pic\build\ATU100-ESP32.elf D:\atu-tgt
exit /b 0

:fail_pic
echo.
echo *** PIC build FAILED ***
exit /b 1

:fail_esp
echo.
echo *** ESP32 build FAILED ***
exit /b 1
