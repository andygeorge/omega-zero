<h1 align="center"><img src="assets/logo/omega-zero-logo@2x.png" width="420" alt="omega-zero"></h1>

<p align="center">A Game Boy-centric frontend for Anbernic H700 handhelds running <a href="https://github.com/pvaibhav/BaseOS">BaseOS</a>. It plays GBA, GBC and GB games, and NES, SNES, Mega Drive, PC Engine and PlayStation games too, on a shelf of cartridges and discs that go down into the handheld when you play them.</p>

<p align="center">A fork of <a href="https://github.com/oauramos/omega-zero">oauramos/omega-zero</a> 1.2.0 that adds the NES, the Mega Drive and the PC Engine, <a href="https://github.com/rommapp/romm">RomM</a>, screen looks, more picture sizes, DELETE, and a boot script of your own.</p>

<p align="center">
<a href="https://github.com/andygeorge/omega-zero/releases"><b>Download</b></a> ·
<a href="CHANGELOG.md"><b>Changelog</b></a> ·
<a href="https://oauramos.github.io/omega-zero/"><b>Upstream's site</b></a> ·
<a href="https://github.com/oauramos/omega-zero/wiki"><b>Upstream's wiki</b></a>
</p>

<img src="site/media/readme/supported-devices.png" width="760" alt="">

## Supported devices

One build runs on all of them: omega-zero lays itself out for the panel it finds.

| Device | Panel | Status |
|---|---|---|
| RG35XX SP | 640x480 | Main target, in daily use |
| RG SP | 720x480 | Supported, not yet retested on hardware |
| RG34XX SP, RG34XX | 720x480 | Supported; rumble and link play not yet tested |
| RG35XX Plus / 2024, H, Pro | 640x480 | Untested |
| RG40XX H, RG40XX V | 640x480 | Untested |
| RG CubeXX | 720x720 | Experimental |
| RG28XX | 480x640, turned | Experimental |

Own an untested one? A [device report](https://github.com/oauramos/omega-zero/wiki/Device-Reports) is the most useful thing you can send.

<img src="site/media/readme/highlights.png" width="760" alt="">

## Highlights

| System | Folder | Files | Core and its licence |
|---|---|---|---|
| Game Boy Advance | `Games/GBA` | `.gba` | [mGBA](https://mgba.io) (MPL-2.0) or [gpSP](https://github.com/libretro/gpsp) (GPL-2.0) |
| Game Boy, Game Boy Color | `Games/GB`, `Games/GBC` | `.gb`, `.gbc` | mGBA |
| NES, Famicom | `Games/NES` | `.nes` | [FCEUmm](https://github.com/libretro/libretro-fceumm) (GPL-2.0) |
| SNES, Super Famicom | `Games/SNES` | `.sfc`, `.smc` | [Snes9x](https://github.com/libretro/snes9x) (non-commercial use only) or [Supafaust](https://github.com/libretro/supafaust) (GPL-2.0) |
| Mega Drive, Genesis | `Games/MD` | `.md`, `.gen`, `.bin` | [Genesis Plus GX](https://github.com/libretro/Genesis-Plus-GX) (non-commercial use only) |
| PC Engine (HuCards) | `Games/PCE` | `.pce` | [Beetle PCE Fast](https://github.com/libretro/beetle-pce-fast-libretro) (GPL-2.0) |
| PlayStation | `Games/PS1` | `.cue` with its `.bin`, `.chd`, `.pbp`, `.m3u` | [PCSX ReARMed](https://github.com/libretro/pcsx_rearmed) (GPL-2.0) |

Where a system has two cores, X on the shelf picks one for each cart.

- A shelf for each system, low-poly and drawn the way a PlayStation drew 3D, with real label scans from ScreenScraper. A game stands as the cart of its region: a Game Pak or a Famicom cart, a SNES or a Super Famicom cart, a Mega Drive or a Genesis cart, a HuCard or a TurboChip. A PlayStation game is its disc, or a stack of them. A pulls the cart down into the handheld, and the game comes on like a tube TV. At power-on, an opening in the style of Mega Man X5's boot terminal tells you the handheld's memory, chip and battery.
- Picture sizes, kept per system. GBA fills the width of a 640x480 screen. A Game Boy game goes from 3x to its own 10:9 to stretched on L1, and back on R1. SELECT+Y takes the other systems round integer, 4:3 and stretched.
- Screen looks on SELECT+X, kept per system: LCD, grid and dot for the Game Boys and the GBA, ported from slot's, and scanlines and CRT for the rest. Screen Filter on SHARP, in Settings, draws none of them and no LCD mask.
- In a game, SELECT+Up and Down set the brightness, and SELECT+Left and Right the blue light filter, which warms the picture in nine steps.
- Resume on boot, save states, rewind (not on the PlayStation), fast-forward, and turbo on held X and Y for the Game Boys, the GBA and the NES.
- The Mega Drive's A, B and C are on Y, B and A, and a six-button game's X, Y and Z on L1, X and R1.
- DISC, on SELECT+MENU in a PlayStation game, puts another disc in. The game resumes with the disc that was in the drive.
- RomM, on X in Settings: type your server's address and pair with the code or the QR code shown. A game sent from RomM goes onto the card and the shelf. Saves sync, but not for the PlayStation or a GBA game on gpSP: a save is fetched when its game goes in from the shelf, sent when the game comes out or the console sleeps or goes off, and kept for later when RomM cannot be reached. A save changed in both places is yours to settle. Save states do not sync.
- Y on the shelf opens DELETE: a game's ROM goes off the card, and its save, save states and label stay. Not for PlayStation games, nor for the last two games of a console not paired with RomM.
- Link play between two handhelds over Wi-Fi, for Game Boy and GBA games: Pokémon trades, Advance Wars, Mario Kart and Tetris.
- Settings on START, in sliding windows in the style of Mega Man Zero's menus: CONFIGS (Fast Forward, Fast Forward Sound, Colour Correction, Screen Filter, Rumble, Labels) and GENERAL (Date & Time, Network, Bluetooth, Theme, About). A tap of SELECT opens CONTROLS, every button on one panel.
- Network: home Wi-Fi, network time, and SSH and SFTP, each ON or OFF. SSH's panel, on Y, shows the login and root's random password.
- Bluetooth, on handhelds that have it: pair, connect or forget a device. Game sound and gamepads over it are still to come.
- Theme: the background's pattern, motion and colour, which the menus take, and the bottom bar's font.
- The power light is dark in a game, the red of a low battery aside. To keep it lit, set `play_light=1` in `Config/omega-zero.state` with the console off.

<img src="site/media/readme/screens.png" width="760" alt="">

## Screens

<p align="center">
<a href="https://oauramos.github.io/omega-zero/"><img src="site/media/loops/lid.webp" width="640" alt="An RG35XX SP drawn in 3D, its lid open on the shelf of carts, Emerald in the middle"></a>
<br><sub>The RG35XX SP in 3D, with omega-zero's own screens on it: the loops play on upstream's <a href="https://oauramos.github.io/omega-zero/">site</a></sub>
</p>

<p align="center">
<img src="site/media/settings.png" width="380" alt="Settings in Night: CONFIGS (Fast Forward 6X, Fast Forward Sound, Colour Correction, Rumble, Labels) and GENERAL (Date and Time, Network, Bluetooth, Theme, About)">
<img src="site/media/amber.png" width="380" alt="The same Settings in Amber, Mega Man Zero's own orange and brown">
<br><sub>Settings, in Night and in Amber</sub>
</p>

<p align="center">
<img src="site/media/network.png" width="380" alt="Network: Wi-Fi, Network Time and SSH on, and the networks around with their padlocks, signal and CONNECTED">
<img src="site/media/bluetooth.png" width="380" alt="Bluetooth: the radio on, and a gamepad connected, headphones paired, a keyboard and a smart band">
<br><sub>Network and Bluetooth</sub>
</p>

<p align="center">
<img src="site/media/theme.png" width="380" alt="Theme: Background Plates, Motion Moving, Colour Night and Font Bold, over the plates pattern">
<img src="site/media/controls.png" width="380" alt="CONTROLS: what every button does on the shelf and in a game, on one panel">
<br><sub>Theme, and CONTROLS on a tap of SELECT</sub>
</p>

<img src="site/media/readme/quick-start.png" width="760" alt="">

## Quick start

1. Write the [BaseOS image](https://github.com/pvaibhav/BaseOS/releases/latest) for your model to a microSD card, put it in **SD1** and boot once.
2. Unzip the newest [release](https://github.com/andygeorge/omega-zero/releases) and copy the contents of its folder to the root of that card.
3. Put your games in the folders of the table above. The PlayStation needs no BIOS; a real one, such as `scph5501.bin`, is used from `BIOS/` when it is there.
4. Boot. On the shelf, START opens Settings and a tap of SELECT shows every button.

Two cards and updating are in upstream's [install guide](https://oauramos.github.io/omega-zero/#install), and the controls in its [wiki](https://github.com/oauramos/omega-zero/wiki); both are written for its 1.2.0.

### Your own boot script and SSH keys

Two optional files in `Config/` on the card, which outlives an update of omega-zero or of BaseOS:

- `Config/boot.sh` is run with `sh`, as root and in the background, once a boot: to start a VPN, say. What it prints goes to `/run/omega-boot/log`.
- `Config/authorized_keys` holds SSH public keys, one a line, added at each start to those root may log in with. A key removed from it stays in `/root/.ssh/authorized_keys` until you remove it there too. Where BaseOS keeps `/` read-only, root's home is in RAM: a restart drops the removed key, and anything else saved in `/root`.

<img src="site/media/readme/credits.png" width="760" alt="">

## Credits and licence

omega-zero is made by **Otávio ([@oauramos](https://github.com/oauramos))**. This fork is kept by [@andygeorge](https://github.com/andygeorge).

- Based on [slot](https://github.com/BrandonKowalski/slot) by [Brandon T. Kowalski](https://github.com/BrandonKowalski) (GPL-3.0). The code that hosts the cores, with their saves, sound and input, is still largely his.
- [BaseOS](https://github.com/pvaibhav/BaseOS) by pvaibhav.
- The cores are those of the table above; Supafaust and Beetle PCE Fast are Mednafen's snes_faust and pce_fast. Their licences and patches, and the source of all but mGBA, ship in `System/licenses/`.
- Type is [Pixel Code](https://github.com/qwerasd205/PixelCode) by Qwerasd (SIL OFL 1.1); every icon is drawn as pixel art. The LCD mask is derived from GigaHerz's LCD3x.
- RomM is reached through [Grout](https://github.com/rommapp/grout)'s library (MIT), which holds [argosy-sigil](https://github.com/rommapp/argosy-sigil) (MPL-2.0); their licences ship in `System/licenses/` too.
- Cart labels come from [ScreenScraper](https://www.screenscraper.fr), fetched with your own account. A cart it has no label for takes its box art from your RomM server, where there is one.

omega-zero is licensed under the GPL-3.0-or-later; see [LICENSE](LICENSE). It began in October 2026 as a modified version of slot. It is written with Claude, and reviewed and tested by its maintainer. The site and these pictures are drawn with its UI kit, [`assets/ui`](assets/ui).

Game Boy, Game Boy Color, Game Boy Advance, Nintendo Entertainment System, Famicom, Super Nintendo Entertainment System and Super Famicom are trademarks of Nintendo. Mega Drive and Genesis are trademarks of Sega. PC Engine and TurboGrafx-16 are trademarks of Konami. PlayStation is a trademark of Sony Interactive Entertainment. Anbernic is a trademark of its owner. This project is not affiliated with any of them.
