@echo off
rem Builds the LuckFox Aura image on Windows with Docker Desktop. Steps: images/luckfox-aura/README.md
cd /d "%~dp0.."
if not exist "..\aura-out" mkdir "..\aura-out"
docker build -q -t aura-windows images/luckfox-aura/windows-container || exit /b 1
docker run --rm --init --user 1000:1000 --group-add 0 -v /var/run/docker.sock:/var/run/docker.sock -v aura-build:/mnt/aura -v "%CD%:/src:ro" -v "%CD%\..\aura-out:/out" aura-windows %*
