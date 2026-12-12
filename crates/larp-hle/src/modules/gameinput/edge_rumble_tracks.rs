//! Xbox audio-linked motor tracks are replaced by USB haptics on DualSense.
use std::sync::atomic::{AtomicUsize, Ordering};

const TRACKS: usize = 0x223_4860;
const TRACKS_ENTRY: [u8; 12] = [0x48, 0x83, 0xec, 0x38, 0xc5, 0xf2, 0x59, 0x05, 0x24, 0x39, 0x61, 0x04];
/// The two-motor submit and the pad-shake manager the helpers hand it.
const SUBMIT: usize = 0x112_d9d0;
const MANAGER: usize = 0xab7_78d0;

static BASE: AtomicUsize = AtomicUsize::new(0);
/// Install on the verified retail image before starting the title.
pub(super) unsafe fn install(base: usize) -> Result<(), String> {
    BASE.store(base, Ordering::Release);
    // SAFETY: the caller provides the mapped retail image before execution.
    unsafe { larp_loader::replace(base + TRACKS, &TRACKS_ENTRY, tracks as *const () as usize) }
        .map_err(|error| error.to_string())
}

/// The Xbox build's, exactly as `0x14112d920` makes them.
fn xbox_shake(v: f32) -> (i32, i32) {
    let v = if v.is_nan() || v < 0.0 { 0.0 } else { v.min(1.0) };
    if v == 0.0 {
        return (0, 0);
    }
    let light = v.mul_add(249.0, 1.0) as i32;
    if v < 0.2 {
        (0, light)
    } else if v > 0.9 {
        (v.mul_add(160.0, 40.0) as i32, 250)
    } else {
        (v.mul_add(160.0, 40.0) as i32, light)
    }
}

/// The title's submit: manager; heavy motor's duration and level; light
/// motor's; delay.
fn submit(duration: i32, (heavy, light): (i32, i32), delay: i32) -> usize {
    let base = BASE.load(Ordering::Acquire);
    // SAFETY: the title's function, called as the helpers call it.
    let submit: extern "system" fn(usize, i32, i32, i32, i32, i32) -> usize =
        unsafe { std::mem::transmute(base + SUBMIT) };
    submit(base + MANAGER, duration, heavy, duration, light, delay)
}

/// In place of its copy, the rumble tracks' way to the motors.
extern "system" fn tracks(duration: i32, intensity: f32) -> usize {
    if super::edge_limiter::active() {
        return 0;
    }
    submit(duration, xbox_shake(intensity), 0)
}

