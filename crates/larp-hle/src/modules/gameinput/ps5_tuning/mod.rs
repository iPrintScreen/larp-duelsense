//! Xbox 1.0.2.1 controller tuning adapted from DualSense PS5 Parity 1.1.
pub(super) mod band;
mod rumble;
mod vehicle;

fn active() -> bool {
    super::playstation::enabled()
}

pub(super) fn install() {
    let Some(base) = crate::runtime::main_image() else { return };
    if crate::runtime::image_size(base) <= 0xab7_78d0 {
        return;
    }
    // SAFETY: caller verified the fingerprint, the title is still stopped,
    // and each installer compares its entry bytes before placing hooks.
    for (label, result) in [
        ("vehicle engine haptics", unsafe { vehicle::install(base) }),
        ("rumble curves and tracks", unsafe { rumble::install(base) }),
    ] {
        match result {
            Ok(()) => tracing::info!(label, "DualSense: PS5 tuning installed"),
            Err(error) => tracing::warn!(label, %error, "DualSense: PS5 tuning skipped"),
        }
    }
}
