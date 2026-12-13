# LARP DualSense environment variables

Set these variables in your launcher before it starts the runner. For setup instructions, see the [quickstart](setup-and-quickstart.md).

## Input, Mouse & DualSense
| Variable | Values | Default | Description |
|---|---|---|---|
| `LARP_CONTROLS` | `auto`, `mnk`, `pad` | `auto` | `mnk` forces PC Mouse & Keyboard mode; `pad` disables Raw Input mouse capture; `auto` uses KB+M until a gamepad is used. |
| `LARP_SDL_PATH` | Folder containing `SDL3.dll` | Folder containing `larp.exe` | Sets where the optional SDL controller backend looks for its DLL. See the [controller guide](controls-and-input.md) for SDL and native DualSense support. |
| `LARP_CONTROLS_INI` | `<path>` | unset (searched) | Explicit `controls.ini` to load. Unset, it is searched at the Larp root and in `data\7952987A\`, beside `larp.exe`, then in the working directory. |
| `LARP_PROMPTS` | `auto`, `playstation`, `keys`, `xbox` | `auto` | In-game button icon style, chosen once at start. `auto` = key caps with `LARP_CONTROLS=mnk` or when no controller is connected, PlayStation symbols if a DualSense/DS4 is connected, otherwise Xbox; `keys` = PC keyboard key caps. |
| `LARP_DS_TRIGGERS` | `0`/`off`, `1`/`on`, `2`, `3` | auto (active while a PS pad is connected, including late-connected pads) | `1` forces the title's native PS5 adaptive triggers (`ps5_trigger`), dynamic light bar, R2 vehicle throttle notch, and PS5 rumble curve (build 1.0.2.1); `0` disables all hooks; `2` fixed strong test; `3` PS5 preset demo. Triggers are automatically released (`0x05`) and motors stopped on exit. |
| `LARP_DS_TRIGGER_STRENGTH` | `strong`, `medium`, `weak`, `off` | `strong` | Live adaptive-trigger force intensity scaling, matching the console trigger effect intensity setting. Also adjustable live in `F10 → Controls`. |
| `LARP_DS_TRIGGER_RUMBLE` | `wall` | dynamic vibration (`0x26`) | Scalar trigger rumble fallback style: default uses dynamic 28–80 Hz vibration (`0x26`); set `wall` for rigid feedback (`0x21`). |
| `LARP_DS_LIGHTBAR` | `#RRGGBB`, `off`, `blue`, `red`, `amber`, `magenta`, `white` | dynamic (title-controlled) | Overrides the DualSense LED lightbar with a fixed color (or `off` to disable the LED); leave unset to follow the title's live PS5 light bar (police lights, character colors). Also adjustable live in `F10 → Controls`. |
| `LARP_DS_TOUCHPAD` | `0`/`off`, `map`, `1`/`on`/`auto`, `split` | `auto` (map pan/pinch + gameplay D-pad swipes) | PlayStation capacitive touchpad features over native HID (DualSense USB `0x01`/BT `0x31` and DualShock 4 USB `0x01`/BT `0x11`). `auto`/`on`: world-map 1-finger pan and 2-finger pinch-zoom (build 1.0.2.1) plus gameplay 4-direction D-pad swipes; `map`: map pan/pinch only; `split`: also maps right-half touchpad clicks to `Menu` while left-half clicks stay `View`; `0`/`off`: disables capacitive gestures (physical click stays `View`). |
| `LARP_DS_HAPTICS` | `0`/`off`, `1`/`on` | auto (starts when a PS pad is connected, including late-connected pads) | Routes the title's `PadHaptics` mixer submix to channels 3–4 (the actuators) of the 4-channel USB DualSense audio endpoint via WASAPI (build 1.0.2.1). Also toggleable in `F10 → Controls`. |
| `LARP_HAPTICS_GAIN_DB` | float dB | `8.0` | Gain in dB applied to the `PadHaptics` USB actuator stream. Also adjustable live (`0` to `+14 dB`) in `F10 → Controls`. |
| `LARP_HAPTICS_PS5_LAYERS` | `0`, `1` | enabled | Set to `0` to disable the extra road haptics layers. |
| `LARP_DS_SPEAKER` | 0, 1 | enabled | Set to 0 to disable onboard USB speaker routing. |
| `LARP_DS_SPEAKER_GAIN_DB` | float dB | +12 dB | Sets speaker gain after the 250 Hz high-pass filter at 48 kHz and before soft limiting from -6 dBFS. Clamped to -24 through +24 dB. |
| `LARP_DS_COP_SCANNER` | 0, 1, false, true | enabled | Routes police dispatch to the active controller speaker. Set to 0 or false for stock dispatch routing. |
| `LARP_DS_SPEED_LIMITER` | 0, 1 | enabled | Set to 0 to disable R2 route-speed hold. |
| `LARP_DS_SPEED_DIAGNOSTICS` | `0`, `1` | enabled | Set to `0` to turn off route-speed diagnostic samples. |
| `LARP_DS_LOG_TRIGGERS` | 0, 1 | disabled | Set to 1 to log trigger payloads and boost decisions. |
| `LARP_HAPTICS_LOG` | `0`, `1` | `0` | Logs `PadHaptics` mixer frame rates, drops, and peak levels every 5 seconds. |
| `LARP_PAD_EFFECTS_LOG` | `0`, `1` | `0` | Logs PS5 R2 vehicle throttle notch state transitions. |
