@echo off
setlocal
set "ROOT=%~dp0"

if not exist "%ROOT%frontend\node_modules" (
  echo Instalando dependencias del frontend...
  pushd "%ROOT%frontend"
  call npm install
  popd
)

echo Iniciando backend (Rust, dentro de WSL)...
start "3bPlaner - backend" /D "%ROOT%backend" cmd /k wsl bash ./dev-wsl.sh

echo Iniciando frontend (React)...
start "3bPlaner - frontend" /D "%ROOT%frontend" cmd /k npm run dev -- --host --open

echo.
echo Frontend: http://localhost:5173
echo Backend:  http://localhost:3100  (la primera vez tarda en compilar)
echo Cierra las ventanas "3bPlaner" para detener los servidores.
endlocal
