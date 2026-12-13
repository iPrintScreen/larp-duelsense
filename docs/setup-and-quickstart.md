# LARP DualSense setup and quickstart

Use this guide to build LARP DualSense on Windows x64 and run it from a compatible LARP runtime. The DualSense features are GPU-independent. This fork has been tested in-game on AMD with a wired DualSense Edge.

## Build the runner

Install Git, Rust through rustup, and Visual Studio C++ Build Tools with the Windows SDK and DXC. In PowerShell, run:

```powershell
git clone https://github.com/iPrintScreen/larp-duelsense.git
Set-Location larp-duelsense
cargo build --locked --release -p larp
```

The runner is written to `target\release\larp.exe`. The source checkout contains the runner code. You'll need your own supported Xbox Series title files and a compatible runtime folder. The title-specific DualSense hooks target build **1.0.2.1**.

## Install and launch

1. Close the current runner. Back up its `bin\larp.exe`, then copy the built `larp.exe` into that `bin\` folder. For a first test, you can use a separate copy of your runtime.
2. Keep the runtime resources your launcher already uses. Shader replacements must be available in `bin\shader-replace\` or through `LARP_SHADER_REPLACE`. The build generates replacement shaders under `target\shader-replace\` when DXC is available.
3. Use your existing launcher if it starts the replacement executable and points to your title, data, and cache directories. For a new launcher, copy `1-Select-Game-Folder.bat` and one of the PlayStation `5-Play-*.bat` templates from [the launcher folder](launchers/README.md) into the runtime root. Run the picker once and select your title executable, then run the template for your existing Series S or Series X profile.
4. To use SDL, put the x64 `SDL3.dll` beside `larp.exe` or set `LARP_SDL_PATH` to its folder. The runner also supports native PlayStation HID without SDL. See the [controller guide](controls-and-input.md#connect-and-choose-a-backend) for backend details.

Keep backups of the previous runner and any saves you plan to move. Your launcher determines the active save and cache locations through `LARP_DATA_DIR` and `LARP_CACHE_DIR`.

## Set up the DualSense Edge

1. Connect it with a USB data cable. Use the **long** trigger stops for adaptive resistance.
2. In Windows **More sound settings → Playback**, enable and unmute the controller playback endpoint. Set it to **Quadraphonic, 48 kHz** where available. Keep your normal speakers or headphones as the default device.
3. Launch with the controller connected. The runner writes the mono speaker mix to USB channel **2** and stereo grip haptics to channels **3–4**.

## Adjust grip and speaker gain

Set environment variables in your launcher before it starts the runner. These are example settings for a PowerShell launcher:

```powershell
$env:LARP_HAPTICS_GAIN_DB = '3'
$env:LARP_DS_SPEAKER_GAIN_DB = '12'
$env:LARP_DS_COP_SCANNER = '1'
```

Grip gain and speaker gain are independent. Speaker gain defaults to **+12 dB**. At 48 kHz, the speaker chain applies a 250 Hz high-pass filter before gain, then soft-limits peaks starting at -6 dBFS. Set `LARP_DS_COP_SCANNER=0` for stock police dispatch routing while leaving other controller speaker audio enabled. In builds that expose the setting, grip gain is also adjustable live in **F10 → Controls**. See the [full environment reference](environment-variables.md#input-mouse--dualsense).

For launch and controller issues, see [Troubleshooting](troubleshooting-and-crashes.md). For downloads and updates, see [Releases](releases.md).
