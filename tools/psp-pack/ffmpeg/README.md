# FFmpeg for Stilwater PSP Setup

`stilwater-ffmpeg.dll` holds the FFmpeg 4.4 decoders Setup uses to convert the game's sound and videos: `xma2`, `wmav2`, `binkvideo`,
`binkaudio_rdft` and `binkaudio_dct`. FFmpeg is free software under the GNU LGPL, version 2.1 or later (no GPL parts are built).
`bink_api.c` and the files in `overlay` are ours, under the same licence.

Source: https://github.com/wmarti/FFmpeg, commit 0604b464c7cb4ebc94940cf1f324a3b26b87717c, unchanged.

Build it yourself (CMake, Ninja, Visual Studio 2022 C++ build tools):

    build.bat FFmpeg <new build folder>

Your DLL must export the functions in `stilwater-ffmpeg.def` and keep the struct layout of FFmpeg 4.4.

## Using your own build

Setup's converter can be run by hand. Open `Stilwater PSP Setup.exe` in PowerShell and save its package:

    $a = [Reflection.Assembly]::LoadFile("<full path>\Stilwater PSP Setup.exe")
    $s = $a.GetManifestResourceStream("payload.zip"); $f = [IO.File]::Create("<full path>\payload.zip"); $s.CopyTo($f); $f.Close()

Unpack `payload.zip`, put your DLL in place of `stilwater-ffmpeg.dll`, and run

    psp-pack.exe <the disc's packfiles folder> setup <new folder> <the disc's videos folder>

Then copy `EBOOT.PBP` into the new folder. That is the finished game.
