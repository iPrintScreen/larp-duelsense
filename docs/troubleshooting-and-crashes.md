# LARP DualSense troubleshooting

## The runner does not start

- Launch from your configured runtime. Check that the launcher points to the intended `bin\larp.exe` and the title executable you selected.
- If the error says there are no replacement shaders, check `bin\shader-replace\` or the folder set by `LARP_SHADER_REPLACE`. See [Install and launch](setup-and-quickstart.md#install-and-launch).
- For a crash or graphics initialization error, capture the exact exit code and the lines immediately before it. If the previous runner works with the same runtime, record both runner versions and whether they used the same profile and settings.

## Adaptive triggers or light bar are inactive

1. Set both Edge trigger stops to long and connect the controller before launch for the first test.
2. Verify the input backend in the launch log. `host pads: from SDL` identifies SDL. `PlayStation pad connected` identifies native HID. If another tool is presenting the controller as a virtual Xbox pad, test with that mapping off.
3. Check that the supported title build is in use, that `LARP_DS_TRIGGERS` is enabled, and that trigger intensity is above Off. Check the light-bar setting separately.

## Grip haptics or speaker are silent

- Confirm the controller playback endpoint is enabled, unmuted, and configured for four channels at 48 kHz. Use USB for this test. See [USB setup](setup-and-quickstart.md#set-up-the-dualsense-edge).
- For grip haptics, look for the log line that says playback is using channels 3 and 4. `LARP_HAPTICS_LOG=1` adds grip mixer diagnostics.
- For the speaker, check that `LARP_DS_SPEAKER` is enabled. The log should show a registered mixer group, an active route, and the first block submitted to USB channel 2 when a speaker cue plays.
- If police dispatch is the only missing cue, check `LARP_DS_COP_SCANNER`. The startup log reports whether the scanner hook is installed and how many call sites were patched. It does not identify each cue played.

## Report an issue

Include the runner commit or release, title build, Windows version, GPU and driver, controller model, USB or Bluetooth, and relevant `LARP_*` settings. Describe the exact steps that reproduce the issue and include the relevant excerpt from `play.log.err` or your launcher log. Review the excerpt for personal paths before posting it. [LARP DualSense issues](https://github.com/iPrintScreen/larp-duelsense/issues)
