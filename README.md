<p align="center">
  <img src=".github/images/banner.jpg" alt="Stilwater PSP. Saints Row, in your pocket." width="100%">
</p>

<p align="center">
  <img src="https://img.shields.io/github/v/release/whompay/StilwaterPSP?style=for-the-badge&label=version&color=ffb93d" alt="Newest version">
  <img src="https://img.shields.io/github/release-date/whompay/StilwaterPSP?style=for-the-badge&label=last%20update&color=ffb93d" alt="Date of the last update">
  <img src="https://img.shields.io/badge/Sony-PSP-2a0f55?style=for-the-badge" alt="Sony PSP">
  <img src="https://img.shields.io/badge/made%20with-Rust-2a0f55?style=for-the-badge" alt="Made with Rust">
</p>

<h3 align="center"><b>Saints Row</b> (2006) on the Sony PSP.<br>The PSP port of <a href="https://github.com/whompay/Stilwater">Stilwater</a>.</h3>

<p align="center">
  <a href="../../releases/latest"><b>Download</b></a> &nbsp;·&nbsp;
  <a href="BUILDING.md"><b>Build it yourself</b></a> &nbsp;·&nbsp;
  <a href="#install"><b>Install</b></a> &nbsp;·&nbsp;
  <a href="#controls"><b>Controls</b></a> &nbsp;·&nbsp;
  <a href="../../issues"><b>Report a bug</b></a>
</p>

<table>
  <tr>
    <td width="50%"><img src=".github/images/church.jpg" alt="The player in a purple mission marker in front of the church"><br><sub>The Saint's Row church</sub></td>
    <td width="50%"><img src=".github/images/cutscene.jpg" alt="Julius talking in a cutscene"><br><sub>Story cutscenes, drawn in real time</sub></td>
  </tr>
  <tr>
    <td><img src=".github/images/shooting.jpg" alt="A gunfight next to Julius"><br><sub>Gunfights with your crew</sub></td>
    <td><img src=".github/images/driving.jpg" alt="Driving a car up to a crossing"><br><sub>Driving, with the radio on</sub></td>
  </tr>
  <tr>
    <td><img src=".github/images/explosion.jpg" alt="Lab equipment exploding"><br><sub>"Crack Down", the first Los Carnales mission</sub></td>
    <td><img src=".github/images/shop.jpg" alt="Buying a gun in Friendly Fire"><br><sub>Buying guns at Friendly Fire</sub></td>
  </tr>
</table>

<p align="center"><sub>Pictures taken in the PPSSPP emulator.</sub></p>

> [!WARNING]
> **This is version 0.1.** Only the start of the story is in, and this version still needs testing on a real PSP. Older versions ran at roughly 15 to 18 FPS on one.

## Install

You need a Windows 10 or 11 PC, your own **Saints Row** Xbox 360 disc image (World version), and a PSP with custom firmware or the [PPSSPP](https://www.ppsspp.org) emulator.

1. Download `Stilwater PSP Setup.exe` from [Releases](../../releases/latest).
2. Connect your PSP by USB, or put its memory stick in your PC. Skip this for PPSSPP.
3. Run Setup, choose your disc image and where to install, and press **Install**.
4. On the PSP, start it under **Game > Memory Stick**. In PPSSPP, open `EBOOT.PBP` in the folder you chose.

Setup builds the PSP game from your disc, which takes about 10 minutes, or longer on an older PC. It needs about 8 GB of free space on the PC while it works, and the finished game takes about 650 MB. Windows may say "unknown publisher", because Setup is not signed.

**Updating:** run the newer Setup and choose the same folder. Your saves are kept.

**Rather not run an installer?** [Build it yourself](BUILDING.md) with a few commands.

## Controls

| Button | On foot | In a car |
|---|---|---|
| Stick | Move | Steer |
| D-pad left / right | Turn the camera | Turn the camera |
| Cross | Sprint (hold) | Gas |
| Square | Jump | Brake |
| Triangle | Shoot, use, enter shops | |
| Circle | Reload | |
| L | Aim (hold) | |
| R | Weapon wheel (hold) | |
| Start | Pause and map | Pause and map |

## What works

- The open city, on foot and by car
- Shooting, followers and the weapon wheel
- Real-time story cutscenes
- Six story missions: Canonized, Back to Basics, Reclamation, Aisha's Favor, ...To Kingdom Come and Crack Down
- Hitman and Chop Shop activities
- The character creator, gun shops, the map and saving

## Known problems

- The rest of the story is not in yet
- Some shop interiors are missing their floor or walls
- The newest version still needs testing on a real PSP

## Your own game files

Setup contains no game artwork, sound or video. It makes them on your PC, from your own disc. Please don't share the finished folder.

## Help out

Pull requests are welcome, above all for speed, missing missions and testing on real PSPs. [BUILDING.md](BUILDING.md) shows how to build it and what is where.

## Port it to something else

Want Stilwater on another console? See [Ports](https://github.com/whompay/Stilwater#ports) on the main page.

## License

Copyright 2026 whompay. What is published here is released under the [Apache License 2.0](LICENSE). The license does not cover content from the Saints Row games, including what the screenshots show.

## Legal

Stilwater PSP is a fan project. It is not affiliated with or endorsed by Volition, THQ Nordic, Deep Silver, Plaion or Sony. Saints Row is a trademark of its owner, and the screenshots show content that belongs to its owners.
