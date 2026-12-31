@echo off
rem usage: build.bat <FFmpeg source folder> <new build folder>
for /f "usebackq delims=" %%i in (`"%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe" -products * -latest -property installationPath`) do set VS=%%i
call "%VS%\VC\Auxiliary\Build\vcvars64.bat" >nul || exit /b 1
rem d1trimfile keeps your folder names out of the DLL
set CFLAGS=/d1trimfile:%~f1\
cmake -S "%~dp0." -B "%~2" -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_C_COMPILER=cl "-DFFMPEG_DIR=%~1" || exit /b 1
cmake --build "%~2"
