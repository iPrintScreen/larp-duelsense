# Windows launchers for LARP DualSense

Use your existing launcher if it already starts the replacement runner and points to your title, data, cache, and runtime resources. For installation steps, see the [quickstart](../setup-and-quickstart.md#install-and-launch).

## Use a PlayStation template

1. Copy `1-Select-Game-Folder.bat` and either `5-Play-SeriesS-Gamepad-PS.bat` or `5-Play-SeriesX-Gamepad-PS.bat` into the runtime root, next to `bin\`. Choose the profile you already use.
2. Run `1-Select-Game-Folder.bat` and select the title executable. The picker saves its path to `game-exe.txt`. To create this file by hand, put the full executable path on the first line and save it as UTF-8 without a BOM.
3. Connect the controller over USB and run the PlayStation template. It selects gamepad mode and PlayStation prompts and writes a timestamped log under `logs\`.

To change a [controller environment variable](../environment-variables.md), set it before the runner starts. In a PowerShell launcher, use `$env:LARP_DS_SPEAKER_GAIN_DB = '3'`. In a batch launcher, use `set "LARP_DS_SPEAKER_GAIN_DB=3"`.
