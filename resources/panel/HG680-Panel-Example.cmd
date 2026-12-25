@echo off
rem Example local launcher: open SSH tunnel to loopback-only hg680-panel.
rem Edit USER, HOST and KEY to match your setup before use.
set USER=ops
set HOST=192.168.10.161
set KEY=%USERPROFILE%\.ssh\id_ed25519_hg680
title HG680 Panel SSH tunnel (keep this window open)
start "" powershell -NoProfile -WindowStyle Hidden -Command "Start-Sleep -Seconds 3; Start-Process 'http://127.0.0.1:18080/'"
ssh -4 -o IdentitiesOnly=yes -o StrictHostKeyChecking=accept-new -o ExitOnForwardFailure=yes -o ServerAliveInterval=30 -i "%KEY%" -N -L 127.0.0.1:18080:127.0.0.1:8080 %USER%@%HOST%
echo.
echo SSH tunnel ended.
pause
