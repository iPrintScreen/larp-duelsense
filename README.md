# LARP DualSense

[![GPLv3](https://img.shields.io/badge/License-GPLv3-blue)](LICENSE)
![Windows x64](https://img.shields.io/badge/Windows-x64-0078D4)
![DualSense Edge](https://img.shields.io/badge/DualSense%20Edge-USB-555)

USB grip haptics, adaptive triggers, and controller speaker audio for the
**DualSense Controllers** on Windows x64. Based on Larp
and tested with a supported Xbox Series title build.

## Features

| Feature | What you get |
|---|---|
| **Grip haptics** | Game-authored stereo feedback on USB channels 3–4, with adjustable grip gain and optional extra road haptics. |
| **Adaptive L2/R2** | Per-weapon trigger resistance and recoil profiles—distinct `L2` aim tension and `R2` trigger break/kickback across pistols, rifles, shotguns, snipers, and automatics. |
| **R2 route-speed hold** | Proportional throttle tapering and rate limiting near the route target reduce RPM surging. Detent hysteresis steadies engagement, and coasting reduces brake-pumping on small speed drops. Press through for instant full-throttle kickdown. |
| **Controller speaker** | Dedicated USB channel 2 with independent gain, automatic stereo and multichannel downmix to mono, and optional police dispatch routing via `LARP_DS_COP_SCANNER`. |
| **Touchpad and light bar** | One-finger map pan, two-finger pinch zoom, and game-driven RGB lighting. The white Player 1 indicator lights while active and clears on exit. |
| **Native HID & SDL support** | Native USB HID and SDL backends retry failed trigger and rumble report writes automatically. |
| **Trigger diagnostics** | Opt-in logs record the weapon hash and known name, L2/R2 payloads, and the boost decision. |

[Build and run](#build-and-run) · [USB setup](#dualsense-usb-setup) ·
[Configuration](#environment-settings) · [Test results](#what-has-been-tested)

## Documentation

- [Setup and quickstart](docs/setup-and-quickstart.md) for building, installing, and setting up DualSense USB audio.
- [Controls and input](docs/controls-and-input.md) for USB and SDL setup, haptics, triggers, the speaker, touchpad, and LEDs.
- [Environment variables](docs/environment-variables.md) for haptics gain, speaker gain, Cop Scanner routing, and other settings.
- [Windows launcher templates](docs/launchers/README.md) for Series S and Series X profiles.
- [Releases and updates](docs/releases.md) for finding builds and updating your runner.
- [FAQ](docs/faq.md) and [troubleshooting](docs/troubleshooting-and-crashes.md) for common setup, audio, and launch issues.

## Build and run

Install Rust with rustup and the Visual Studio C++ build tools with a Windows
SDK and DXC. Run these commands from the repository root:

```powershell
cargo build --release
cargo check --locked --workspace
```

The runner is written to `target/release/larp.exe`. The build uses the pinned
Rust toolchain and checks shader compilation as part of building the runner.
See [setup and quick start](docs/setup-and-quickstart.md) for configuring a
runtime folder, including SDL and graphics runtime setup. Back up the
installed runner before replacing it. The repository supplies the runner
source. You supply the supported title and its data.

## DualSense USB setup

1. Connect the DualSense  using a USB data cable. Set both
   trigger stops to **long** to allow adaptive trigger effects.
   [Sony controller manual](https://www.playstation.com/content/dam/global_pdc/en/corporate/support/manuals/accessories/ps5-accessories/dualsense-wireless-controller-edge/CFI-ZCP1_PS5_Wireless_Controller_Instruction_Manual%24en.pdf#page=16)
2. In Windows, open **More sound settings → Playback**. Select the
   controller playback device and choose **Configure → Quadraphonic**
   when available. The haptics path expects a four-channel, 48 kHz USB
   playback endpoint. Keep the endpoint enabled and unmuted.
3. Keep your normal speakers or headphones as the default playback device.
   The runner opens the controller endpoint separately for grip haptics and
   speaker playback.

| USB channel | Signal |
|---|---|
| 2 | Mono onboard speaker mix |
| 3–4 | Left and right grip haptics |

If triggers work but the grips are quiet, check that Windows exposes the
controller playback device with four channels at 48 kHz. If the trigger
mechanics feel inactive, check both physical stop sliders first.

## Trigger behavior

Strong mode increases resistance for verified on-foot weapon reports.
The runner preserves the original trigger mode and zones, and applies the
same curve to companion aim feedback when the report contains a weapon stop.

| Native strength | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 |
|---|---|---|---|---|---|---|---|---|---|
| Strong weapon output | 0 | 2 | 4 | 6 | 7 | 7 | 8 | 8 | 8 |

Vehicle effects in Strong mode use native strengths, including L2 brake
resistance, R2 throttle resistance, and the limiter detent. At the detent,
the limiter uses the available route target. Press through the detent for
kickdown. The hold tolerates small R2 movements around the notch and coasts
through minor overspeed. The limiter needs a valid route target to hold speed.
Grip and speaker gain are independent of trigger intensity.

## Environment settings

Set variables in the launch environment before starting the runner.

| Variable | Behavior |
|---|---|
| `LARP_DS_LOG_TRIGGERS` | Trigger payload and boost-decision diagnostics. Disabled by default. Set to `1` to enable. |
| `LARP_DS_TRIGGER_STRENGTH` | `medium` (default), `strong`, `weak`, or `off`. |
| `LARP_DS_HAPTICS` | Set to `0` to turn off USB grip haptics. |
| `LARP_HAPTICS_GAIN_DB` | Grip gain adjustment in dB. Set a positive value for more grip strength or a negative value for less. |
| `LARP_HAPTICS_PS5_LAYERS` | Set to `0` to disable the extra road haptics layers. |
| `LARP_DS_SPEAKER` | Set to `0` to disable onboard speaker routing. |
| `LARP_DS_SPEAKER_GAIN_DB` | Defaults to +12 dB after a 250 Hz high-pass filter at 48 kHz and before soft limiting from -6 dBFS. |
| `LARP_DS_COP_SCANNER` | Routes police dispatch to the active DualSense speaker by default (`1`). Set to `0` or `false` for stock dispatch routing. |
| `LARP_DS_SPEED_LIMITER` | Set to `0` to disable the adaptive speed limiter. |

For example, add these lines in your PowerShell launcher before it starts
the runner to raise grip gain and enable diagnostics for one test:

```powershell
$env:LARP_HAPTICS_GAIN_DB = '3'
$env:LARP_DS_LOG_TRIGGERS = '1'
```

## What has been tested

- **In-game with a wired DualSense Edge.** The Strong weapon boost
  applied on foot before and after driving. Captured HID reports confirmed
  that brake and R2 detent strengths matched the native requests.
- **Windows x64 build.** A clean release build succeeded. The public source
  passed the workspace compilation check and 129 automated tests across
  the input, weapon-state, and vehicle-notch paths.


Run the focused test suites from the repository root:

```powershell
cargo test --locked -p larp-hle --lib modules::gameinput
cargo test --locked -p larp-hle --lib equipped_weapon_hash_detects_unarmed_and_pistol
cargo test --locked -p larp-loader --lib vehicle_notch
```

The two hardware tests are marked ignored and require a connected controller.

## Credits and license

### Upstream runner

- **Original `larp` (`1c2a608`, `GPL-3.0-or-later`)** by CNF.

### DualSense contributions

- DualSense parity work draws on [Chris346logo's parity project](https://github.com/Chris346logo/dualsense-ps5-parity) and the [LarpCity controller work](https://github.com/larpcity/larp).
- Weapon names use JOAAT-verified entries from [NotHGM's hash database](https://github.com/NotHGM/gta6-hash-database) and [OnlyMoisties' weapon name table](https://github.com/OnlyMoisties/gta6-native-db).

### License

Copyright (c) 2026 iPrintScreen for the DualSense Edge additions.

This distribution uses the GNU General Public License version 3 (GPL-3.0).
Upstream copyright notices and any upstream “or later” permissions are
preserved. See [LICENSE](LICENSE) for the full text.
