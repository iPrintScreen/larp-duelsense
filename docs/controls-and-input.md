# DualSense controls and input

## Connect and choose a backend

Connect the DualSense or DualSense Edge over USB for grip haptics and the onboard speaker. On the Edge, use the long trigger stops for adaptive resistance. Follow the [USB setup](setup-and-quickstart.md#set-up-the-dualsense-edge) to configure the controller playback endpoint.

LARP DualSense supports native PlayStation HID and SDL. To use SDL, install the Windows x64 `SDL3.dll` beside the runner or set `LARP_SDL_PATH` to its folder. The startup log identifies the active backend with `host pads: from SDL` or `PlayStation pad connected`. If a remapper exposes the controller as a virtual Xbox pad, disable that mapping for your DualSense test. [SDL releases](https://github.com/libsdl-org/SDL/releases)

Set `LARP_CONTROLS=pad` to use gamepad mode and `LARP_PROMPTS=playstation` to select PlayStation icons. Auto prompt selection happens at startup.

## Controller features

| Feature | How to use it |
|---|---|
| Grip haptics | The four-channel, 48 kHz USB endpoint carries stereo grip haptics on channels 3–4. Adjust strength with `LARP_HAPTICS_GAIN_DB`. |
| Onboard speaker | The same endpoint carries the mono speaker mix on channel 2. Adjust it with `LARP_DS_SPEAKER_GAIN_DB`. Set `LARP_DS_COP_SCANNER=0` to keep police dispatch on its stock route. |
| Adaptive triggers | In Strong mode, eligible weapon effects get extra resistance and driving effects retain their native strengths. Set `LARP_DS_TRIGGER_STRENGTH` to choose the intensity. |
| R2 route-speed hold | Rest R2 against the notch to follow the route target when available. Press through for full throttle. Ease back to the notch to resume after rearm. |
| Touchpad | Drag with one finger to pan the map and pinch with two to zoom. Set `LARP_DS_TOUCHPAD=map` for map gestures only or `0` to disable capacitive gestures. |
| Light bar and player indicator | The RGB light bar follows the game by default. Use `LARP_DS_LIGHTBAR` to override its color. The white Player 1 indicator lights while the controller is active. |

See [controller environment variables](environment-variables.md) for the full list of switches and diagnostics. If a feature stays inactive, see [troubleshooting](troubleshooting-and-crashes.md).
