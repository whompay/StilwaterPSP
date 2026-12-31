# Build Stilwater PSP yourself

No Setup needed. You need your own Saints Row Xbox 360 disc image (World version).

## You need

- Windows 10 or 11, 64-bit, about 20 GB of free space, and 8 GB of memory or more
- [Git](https://git-scm.com/download/win)
- [Rust](https://rustup.rs) 1.98 or newer
- [Visual Studio Build Tools 2022](https://visualstudio.microsoft.com/downloads/) with **Desktop development with C++**

Add the PSP tools once:

```powershell
rustup toolchain install nightly-2026-09-01 --component rust-src
cargo install cargo-psp --version 0.2.8
```

## Get the source

This port shares code with the PC engine, so the two folders must lie side by side, with the engine's called `stilwater`.

```powershell
git clone https://github.com/whompay/Stilwater.git stilwater
git clone https://github.com/whompay/StilwaterPSP.git stilwater-psp
```

## Build the game

**1. Copy the game's data from your disc image** (about 5 GB, into `stilwater\extracted`):

```powershell
cd stilwater
cargo run --release -p srtool -- iso "C:\path\to\Saints Row.iso" extracted
cd ..\stilwater-psp
```

**2. Convert it for the PSP** (about 10 minutes, into a new folder called `game`):

```powershell
cargo run --release --manifest-path tools\psp-pack\Cargo.toml -- ..\stilwater\extracted\packfiles setup game ..\stilwater\extracted\videos
```

**3. Build the PSP program and put it with the rest:**

```powershell
powershell -ExecutionPolicy Bypass -File build.ps1
copy dist\StilwaterPSP\EBOOT.PBP game\
```

`game` is now the finished game. Open `game\EBOOT.PBP` in PPSSPP, or copy the folder to `PSP\GAME\StilwaterPSP` on your memory stick. Please don't share it, because it is made from your disc.

If you only change the PSP program (`src`), repeat step 3. If you change the converter (`tools/psp-pack`), repeat step 2 with a new folder.

## Update

Get the newest source of both folders:

```powershell
git -C ..\stilwater pull
git pull
```

Then repeat step 3. If something in `tools/psp-pack` or the engine changed, repeat step 2 first, with a new folder. Your saves are not in the game folder, so they are kept.

## What is where

| Folder | What it does |
|---|---|
| `src` | the PSP program |
| `tools/psp-pack` | turns the disc's files into PSP files |
| `vendor` | two libraries with changes for the PSP: `psp` and `libm` (both MIT) |

## Pull requests

Test in PPSSPP at least, and say if you tried a real PSP and which model. Speed and memory are the hard part: a PSP-1000 has about 24 MB free. Older versions ran at roughly 15 to 18 FPS on a real PSP, so anything that makes it faster is very welcome.

Please never add anything copied from the game: no artwork, sound, video, text dumps or game code.
