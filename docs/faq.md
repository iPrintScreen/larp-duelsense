# LARP DualSense FAQ

## Do I need SDL?

The runner supports native PlayStation HID and also sends DualSense adaptive triggers and light-bar effects through SDL when that backend is active. See [controller setup](controls-and-input.md#2-playstation-dualsense--dualsense-edge--dualshock-4).

## Why do my triggers work while the grips and speaker are quiet?

Triggers use HID. Grip haptics and the onboard speaker use the separate four-channel, 48 kHz USB audio endpoint. Check the USB cable and Windows playback configuration in the [quickstart](setup-and-quickstart.md#set-up-the-dualsense-edge).

## Can I adjust the speaker and grip strength separately?

Yes. Set `LARP_DS_SPEAKER_GAIN` for the speaker and `LARP_HAPTICS_GAIN_DB` for the grips. Set `LARP_DS_COP_SCANNER=0` to keep police dispatch on its stock route. See [gain setup](setup-and-quickstart.md#adjust-grip-and-speaker-gain).

## How do I use the R2 speed hold?

In a supported driving state, rest R2 at the resistance notch. The limiter follows the available route target and tapers throttle near it. Push through the notch for full-throttle kickdown. Easing back to the notch resumes speed hold after rearm. Set `LARP_DS_SPEED_LIMITER=0` to disable it.

## Will this work on NVIDIA?

The controller features are GPU-independent. In-game testing of this fork has been on AMD. NVIDIA behavior for this exact runner has yet to be verified.

## Where do I get the runner and launcher?

See [Releases](releases.md) for available assets, or [build the runner](setup-and-quickstart.md#build-the-runner). You can use a compatible existing launcher or the [included templates](launchers/README.md).
