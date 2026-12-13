//! USB playback of the title's mono controller-speaker mix.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicUsize, Ordering};

use windows_sys::Win32::System::{
    Diagnostics::Debug::FlushInstructionCache,
    Memory::{PAGE_EXECUTE_READ, VirtualProtect},
    Threading::GetCurrentProcess,
};

use super::haptics::{FRAME, GROUP_BUFFERS, GROUP_CHANNELS, GROUP_OUTPUT};

// The pointer table must end before the mixer group's output-object field.
const MAX_PLANES: usize = (GROUP_OUTPUT - GROUP_BUFFERS) / size_of::<*const f32>();
const BACKLOG: usize = 2048;
const SPEAKER_GAIN_DB: &str = "LARP_DS_SPEAKER_GAIN_DB";
const DEFAULT_GAIN_DB: f32 = 12.0;
// Bilinear 250 Hz one-pole high-pass at the USB endpoint's fixed 48 kHz rate.
const HIGH_PASS_FEEDBACK: f32 = 0.967_799_07;
const HIGH_PASS_INPUT: f32 = (1.0 + HIGH_PASS_FEEDBACK) * 0.5;
const LIMITER_KNEE: f32 = 0.501_187_2; // -6 dBFS
const LIMITER_CEILING: f32 = 0.99;
const MANAGER: usize = 0xa92_4088;
const CREATE_GROUP: usize = 0x180_e380;
const REGISTER_GROUP: usize = 0x58f_baa0;
const INIT: usize = 0x1d2_dda2;
const INIT_BYTES: &[u8] = &[0xe8, 0x89, 0x52, 0xf8, 0x03];
const FALLBACK: usize = 0x4de_69cf;
const FALLBACK_BYTES: &[u8] = &[0xbf, 2, 0, 0, 0, 0xe9, 0xdf, 0xfd, 0xff, 0xff];
const SEND: usize = 0x4de_6bbd;
const SEND_BYTES: &[u8] = &[0x83, 0xfd, 6, 0x0f, 0x84, 0xf6, 3, 0, 0];
const LOOKUP_TABLE: usize = 0x674_f470;
const SPEAKER_SLOT: usize = LOOKUP_TABLE + (6 - 2) * 4;
const SLOT_BYTES: &[u8] = &[0xa7, 0x7e, 0x69, 0xfe];
const COP_SCANNER_STARTS: &[(usize, &[u8])] = &[
    (0x0b9_a36c, &[0xe8, 0x3f, 0xd2, 0x90, 0xff]),
    (0x0b9_a41c, &[0xe8, 0x8f, 0xd1, 0x90, 0xff]),
];
const START_VOICE: usize = 0x04a_75b0;

static BASE: AtomicUsize = AtomicUsize::new(0);
static INSTALLED: AtomicBool = AtomicBool::new(false);
static ENDPOINT: AtomicBool = AtomicBool::new(false);
static HID_READY: AtomicBool = AtomicBool::new(false);
static AUDIO_LOGGED: AtomicBool = AtomicBool::new(false);
static SELECTED: AtomicI32 = AtomicI32::new(-1);
static GROUP: AtomicUsize = AtomicUsize::new(0);
static GROUP_ID: AtomicI32 = AtomicI32::new(-1);
static GAIN: AtomicU32 = AtomicU32::new(0);
static QUEUE: Mutex<SpeakerQueue> = Mutex::new(SpeakerQueue {
    samples: VecDeque::new(),
    high_pass: HighPass { input: 0.0, output: 0.0 },
});
static ROUTE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Default)]
struct SpeakerQueue {
    samples: VecDeque<f32>,
    high_pass: HighPass,
}

#[derive(Default)]
struct HighPass {
    input: f32,
    output: f32,
}

impl HighPass {
    fn process(&mut self, sample: f32, gain: f32) -> f32 {
        if !sample.is_finite() {
            *self = Self::default();
            return 0.0;
        }
        let filtered = HIGH_PASS_INPUT * (sample - self.input)
            + HIGH_PASS_FEEDBACK * self.output;
        if !filtered.is_finite() {
            *self = Self::default();
            return 0.0;
        }
        self.input = sample;
        self.output = filtered;
        soft_limit(filtered * gain)
    }
}

fn soft_limit(sample: f32) -> f32 {
    let magnitude = sample.abs();
    if magnitude <= LIMITER_KNEE {
        return sample;
    }
    // Unity slope at the knee, then smoothly approach the ceiling.
    let headroom = LIMITER_CEILING - LIMITER_KNEE;
    let excess = magnitude - LIMITER_KNEE;
    (LIMITER_CEILING - headroom * (headroom / (headroom + excess))).copysign(sample)
}

fn queue() -> std::sync::MutexGuard<'static, SpeakerQueue> {
    QUEUE.lock().unwrap_or_else(|error| error.into_inner())
}

fn gain(text: Option<&str>) -> f32 {
    let db = text
        .and_then(|value| value.trim().parse::<f32>().ok())
        .filter(|db| db.is_finite())
        .unwrap_or(DEFAULT_GAIN_DB);
    10.0_f32.powf(db.clamp(-24.0, 24.0) / 20.0)
}

pub(super) fn installed() -> bool {
    INSTALLED.load(Ordering::Acquire)
}

fn update_route() {
    let _guard = ROUTE_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let id = if ENDPOINT.load(Ordering::Acquire) && HID_READY.load(Ordering::Acquire) {
        GROUP_ID.load(Ordering::Acquire)
    } else {
        -1
    };
    if SELECTED.swap(id, Ordering::AcqRel) != id {
        if id < 0 {
            let mut queue = queue();
            queue.samples.clear();
            queue.high_pass = HighPass::default();
            AUDIO_LOGGED.store(false, Ordering::Relaxed);
        }
        tracing::info!(group_id = id, "controller speaker route changed");
    }
}

pub(super) fn wants_hid() -> bool {
    installed() && ENDPOINT.load(Ordering::Acquire) && GROUP_ID.load(Ordering::Acquire) >= 0
}

pub(super) fn is_hid_ready() -> bool {
    HID_READY.load(Ordering::Acquire)
}

pub(super) fn hid_ready(ready: bool) {
    if HID_READY.swap(ready, Ordering::AcqRel) != ready {
        update_route();
    }
}

pub(super) struct Endpoint(bool);

impl Endpoint {
    pub(super) fn start(rate: u32, channels: usize) -> Self {
        let enabled = installed() && rate == 48_000 && channels == 4;
        ENDPOINT.store(enabled, Ordering::Release);
        update_route();
        if installed() {
            tracing::info!(enabled, rate, channels, "controller speaker USB endpoint");
        }
        Self(enabled)
    }
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        if self.0 {
            ENDPOINT.store(false, Ordering::Release);
            hid_ready(false);
            update_route();
        }
    }
}

/// Updates only the speaker fields in the common USB output payload.
pub(super) fn set_hid(block: &mut [u8], enabled: bool) {
    block[0] |= 0x80;
    block[7] = (block[7] & !0x30) | if enabled { 0x30 } else { 0 };
    if enabled {
        block[0] |= 0x20;
        block[5] = 0x64;
    }
}

/// Copies one mixer block into the mono speaker queue.
///
/// # Safety
/// The mixer hook supplies a live group whose non-null channel pointers
/// address complete FRAME-sample blocks for the duration of the call.
pub(super) unsafe fn capture(group: usize) {
    if group == 0 || SELECTED.load(Ordering::Acquire) < 0 || GROUP.load(Ordering::Acquire) != group {
        return;
    }
    let channels = unsafe { *((group + GROUP_CHANNELS) as *const u32) } as usize;
    if !(1..=MAX_PLANES).contains(&channels) {
        return;
    }
    // The per-group output hook exposes planar PCM, one pointer per channel.
    // The interleaved layout belongs to the later WASAPI output step.
    let planes = unsafe {
        std::slice::from_raw_parts((group + GROUP_BUFFERS) as *const *const f32, channels)
    };
    if planes.iter().any(|plane| plane.is_null()) {
        return;
    }
    let mut mono = [0.0; FRAME];
    let samples = if let [plane] = planes {
        unsafe { std::slice::from_raw_parts(*plane, FRAME) }
    } else {
        let weight = 1.0 / channels as f32;
        for &plane in planes {
            let samples = unsafe { std::slice::from_raw_parts(plane, FRAME) };
            for (sum, &sample) in mono.iter_mut().zip(samples) {
                *sum += sample * weight;
            }
        }
        &mono
    };
    let ring = &mut queue().samples;
    if SELECTED.load(Ordering::Acquire) >= 0 {
        if ring.is_empty() && samples.iter().all(|sample| *sample == 0.0) {
            return;
        }
        let over = (ring.len() + FRAME).saturating_sub(BACKLOG);
        ring.drain(..over);
        ring.extend(samples);
    }
}

pub(super) fn queued() -> usize {
    if SELECTED.load(Ordering::Acquire) < 0 {
        0
    } else {
        queue().samples.len()
    }
}

pub(super) fn render(out: &mut [f32], channels: usize) {
    if channels != 4 || SELECTED.load(Ordering::Acquire) < 0 {
        return;
    }
    let gain = f32::from_bits(GAIN.load(Ordering::Relaxed));
    let mut queue = queue();
    let SpeakerQueue { samples, high_pass } = &mut *queue;
    let frames = (out.len() / channels).min(samples.len());
    if frames > 0 && !AUDIO_LOGGED.swap(true, Ordering::Relaxed) {
        tracing::info!("controller speaker: first audio block submitted to USB channel 2");
    }
    for (frame, sample) in out.chunks_exact_mut(channels).zip(samples.drain(..frames)) {
        frame[1] = high_pass.process(sample, gain);
    }
}

unsafe extern "system" fn init_groups() {
    let base = BASE.load(Ordering::Acquire);
    // The displaced call must always run, including if installation was rolled back.
    let original: unsafe extern "system" fn() = unsafe { std::mem::transmute(base + 0x5cb_3030) };
    unsafe { original() };
    if !installed() {
        return;
    }
    GROUP_ID.store(-1, Ordering::Release);
    GROUP.store(0, Ordering::Release);
    update_route();

    let manager = unsafe { *((base + MANAGER) as *const usize) };
    if manager == 0 {
        tracing::warn!("controller speaker mixer manager unavailable");
        return;
    }
    let registered = unsafe { *((manager + 0x12d0) as *const u32) };
    if registered >= 18 {
        tracing::warn!(registered, "controller speaker registration table full");
        return;
    }
    let capacity = unsafe { *((manager + 0x10) as *const u32) };
    let count_before = unsafe { *((manager + 0x14) as *const u32) };
    if count_before >= capacity || unsafe { *((manager + 0x18) as *const usize) } == 0 {
        tracing::warn!(count_before, capacity, "controller speaker mixer group unavailable");
        return;
    }
    let create: unsafe extern "system" fn(usize, *const u8, u32, u8, u8, i32) -> usize =
        unsafe { std::mem::transmute(base + CREATE_GROUP) };
    let register: unsafe extern "system" fn(usize, usize) =
        unsafe { std::mem::transmute(base + REGISTER_GROUP) };
    let group = unsafe { create(manager, c"DualSense Speaker".as_ptr().cast(), 1, 1, 0, -1) };
    if group == 0 {
        tracing::warn!("controller speaker mixer group creation failed");
        return;
    }
    let groups = unsafe { *((manager + 0x18) as *const usize) };
    let count = unsafe { *((manager + 0x14) as *const u32) };
    let valid_group = group.checked_sub(groups)
        .filter(|offset| groups != 0 && offset % 0x820 == 0 && offset / 0x820 < count as usize);
    let Some(offset) = valid_group else {
        tracing::warn!(count, "controller speaker mixer group index invalid");
        return;
    };
    unsafe { register(manager, group) };
    GROUP.store(group, Ordering::Release);
    let group_id = (offset / 0x820) as i32;
    GROUP_ID.store(group_id, Ordering::Release);
    tracing::info!(group_id, "controller speaker mixer group registered");
    update_route();
}

fn displacement(from: usize, to: usize) -> Result<[u8; 4], String> {
    i32::try_from(to as i64 - from as i64)
        .map(i32::to_le_bytes)
        .map_err(|_| "speaker branch is out of range".into())
}

fn jump(from: usize, to: usize, width: usize, opcode: u8) -> Result<Vec<u8>, String> {
    let mut code = vec![0x90; width];
    code[0] = opcode;
    code[1..5].copy_from_slice(&displacement(from + 5, to)?);
    Ok(code)
}

fn selector_code() -> Vec<u8> {
    // mov rax, &SELECTED; mov eax, [rax]; test eax, eax
    let mut code = vec![0x48, 0xb8];
    code.extend_from_slice(&(&SELECTED as *const AtomicI32 as u64).to_le_bytes());
    code.extend_from_slice(&[0x8b, 0x00, 0x85, 0xc0]);
    code
}

const COP_SCANNER_ENV: &str = "LARP_DS_COP_SCANNER";

fn cop_scanner_enabled(raw: Option<&std::ffi::OsStr>) -> bool {
    let Some(raw) = raw else { return true };
    if raw.to_string_lossy().trim().is_empty() {
        return false;
    }
    !matches!(
        larp_core::switch::word_in(
            COP_SCANNER_ENV,
            Some(raw),
            &["1", "on", "true", "yes", "0", "off", "false", "no"],
        ),
        Some("0" | "off" | "false" | "no")
    )
}

fn cop_scanner_sites(enabled: bool) -> &'static [(usize, &'static [u8])] {
    if enabled { COP_SCANNER_STARTS } else { &[] }
}

/// Restores the controller scanner route at either dispatch-only voice start.
/// R9 holds the fully built voice descriptor. Leave the stock selector in place
/// when the controller speaker is unavailable and tail-call the original target.
fn cop_scanner_start_code(stub: usize, start_voice: usize) -> Result<Vec<u8>, String> {
    let mut code = vec![0x9c, 0x50]; // pushfq; push rax
    code.extend(selector_code());
    // js over the store; mov byte ptr [r9 + 0x394], 6
    code.extend_from_slice(&[0x78, 8, 0x41, 0xc6, 0x81, 0x94, 3, 0, 0, 6]);
    code.extend_from_slice(&[0x58, 0x9d]); // pop rax; popfq
    code.extend(jump(stub + code.len(), start_voice, 5, 0xe9)?);
    Ok(code)
}

/// Installs only on the verified title build, before any title code runs.
pub(super) unsafe fn install(base: usize, size: usize) -> Result<(), String> {
    if std::env::var("LARP_DS_SPEAKER").is_ok_and(|value| value.trim() == "0") {
        tracing::info!("controller speaker disabled by launch setting");
        return Ok(());
    }
    let cop_scanner = cop_scanner_enabled(std::env::var_os(COP_SCANNER_ENV).as_deref());
    let dispatch_sites = cop_scanner_sites(cop_scanner);
    let mut sites = vec![
        (INIT, INIT_BYTES),
        (FALLBACK, FALLBACK_BYTES),
        (SEND, SEND_BYTES),
        (SPEAKER_SLOT, SLOT_BYTES),
    ];
    sites.extend_from_slice(dispatch_sites);
    for &(site, expected) in &sites {
        if site + expected.len() > size
            || unsafe { std::slice::from_raw_parts((base + site) as *const u8, expected.len()) }
                != expected
        {
            return Err(format!(
                "controller speaker signature mismatch at {site:#x}"
            ));
        }
    }
    BASE.store(base, Ordering::Release);
    let gain_setting = std::env::var(SPEAKER_GAIN_DB)
        .or_else(|_| std::env::var("LARP_DS_SPEAKER_GAIN"))
        .ok();
    GAIN.store(gain(gain_setting.as_deref()).to_bits(), Ordering::Relaxed);
    queue().samples.reserve(BACKLOG);

    let page =
        larp_loader::near_data(base + LOOKUP_TABLE, 4096).map_err(|error| error.to_string())?;
    let (initial, fallback, send, lookup, dispatch) =
        (page, page + 64, page + 128, page + 192, page + 256);

    let mut init_code = vec![0xff, 0x25, 0, 0, 0, 0];
    init_code.extend_from_slice(&(init_groups as *const () as u64).to_le_bytes());

    let mut fallback_code = vec![0x9c, 0x50]; // pushfq; push rax
    fallback_code.extend(selector_code());
    // Choose selector 2 or 6 without changing registers used by the caller.
    fallback_code.extend_from_slice(&[0xbf, 2, 0, 0, 0, 0x78, 5, 0xbf, 6, 0, 0, 0, 0x58, 0x9d]);
    fallback_code.extend(jump(
        fallback + fallback_code.len(),
        base + 0x4de_67b8,
        5,
        0xe9,
    )?);

    let mut send_code = vec![0x83, 0xfd, 6, 0x75, 23, 0x50]; // Non-speaker voices take the stock path.
    send_code.extend(selector_code());
    send_code.extend_from_slice(&[0x58, 0x79, 5]); // Active speaker uses the ordinary group send.
    send_code.extend(jump(send + send_code.len(), base + 0x4de_6fbc, 5, 0xe9)?);
    send_code.extend(jump(
        send + send_code.len(),
        base + SEND + SEND_BYTES.len(),
        5,
        0xe9,
    )?);

    let mut lookup_code = selector_code();
    lookup_code.extend_from_slice(&[0x79, 2, 0x31, 0xc0, 0xc3]); // Return stock zero if unavailable.

    let dispatch_code = cop_scanner
        .then(|| cop_scanner_start_code(dispatch, base + START_VOICE))
        .transpose()?;

    for (dst, code) in [
        (initial, init_code),
        (fallback, fallback_code),
        (send, send_code),
        (lookup, lookup_code),
    ]
    .into_iter()
    .chain(dispatch_code.map(|code| (dispatch, code)))
    {
        unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), dst as *mut u8, code.len()) };
    }
    let mut old = 0;
    if unsafe { VirtualProtect(page as _, 4096, PAGE_EXECUTE_READ, &mut old) } == 0 {
        return Err("could not make speaker code executable".into());
    }
    unsafe { FlushInstructionCache(GetCurrentProcess(), page as _, 4096) };

    let mut replacements = vec![
        jump(base + INIT, initial, INIT_BYTES.len(), 0xe8)?,
        jump(base + FALLBACK, fallback, FALLBACK_BYTES.len(), 0xe9)?,
        jump(base + SEND, send, SEND_BYTES.len(), 0xe9)?,
        displacement(base + LOOKUP_TABLE, lookup)?.to_vec(),
    ];
    for &(site, expected) in dispatch_sites {
        replacements.push(jump(base + site, dispatch, expected.len(), 0xe8)?);
    }
    for (index, &(site, expected)) in sites.iter().enumerate() {
        if let Err(error) =
            unsafe { larp_loader::patch(base + site, expected, &replacements[index]) }
        {
            for (&(site, expected), replacement) in sites[..index].iter().zip(&replacements).rev() {
                unsafe { larp_loader::patch(base + site, replacement, expected) }
                    .map_err(|error| format!("speaker patch rollback failed: {error}"))?;
            }
            return Err(error.to_string());
        }
    }
    INSTALLED.store(true, Ordering::Release);
    tracing::info!(
        cop_scanner,
        cop_scanner_call_sites = dispatch_sites.len(),
        "controller speaker route 6 hooks installed"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speaker_gain_defaults_and_rejects_invalid_numbers() {
        assert_eq!(gain(Some("0")), 1.0);
        assert_eq!(gain(Some("NaN")), gain(None));
        assert_eq!(gain(None), gain(Some("12")));
        assert_eq!(gain(Some("99")), gain(Some("24")));
    }

    #[test]
    fn boosted_speech_is_soft_limited_above_the_knee() {
        let pre_limiter = LIMITER_KNEE * gain(Some("12"));
        assert!((pre_limiter - 10.0_f32.powf(6.0 / 20.0)).abs() < 0.000_01);
        let output = soft_limit(pre_limiter);
        assert!(output > soft_limit(1.0) && output < 1.0);
        assert_eq!(soft_limit(-pre_limiter), -output);
        assert_eq!(soft_limit(LIMITER_KNEE), LIMITER_KNEE);
        let just_above = LIMITER_KNEE + 0.000_1;
        assert!((soft_limit(just_above) - just_above).abs() < 0.000_01);
        assert!(soft_limit(100.0) > output && soft_limit(100.0) < 1.0);
    }

    #[test]
    fn speaker_high_pass_removes_dc_before_boosting() {
        let mut filter = HighPass::default();
        let boost = gain(None);
        let initial = filter.process(LIMITER_KNEE, boost);
        assert!(initial > LIMITER_KNEE && initial < 1.0);
        let settled = (0..512).fold(initial, |_, _| filter.process(LIMITER_KNEE, boost));
        assert!(settled.abs() < 0.000_01);
    }

    #[test]
    fn cop_scanner_defaults_on_and_honors_switch_words() {
        use std::ffi::OsStr;

        assert!(cop_scanner_enabled(None));
        for value in ["1", " TRUE ", "on", "yes"] {
            assert!(cop_scanner_enabled(Some(OsStr::new(value))));
        }
        for value in ["0", " FALSE ", "off", "no", ""] {
            assert!(!cop_scanner_enabled(Some(OsStr::new(value))));
        }
    }

    #[test]
    fn cop_scanner_toggle_patches_both_calls_or_leaves_both_stock() {
        use std::ffi::OsStr;

        let enabled = cop_scanner_sites(cop_scanner_enabled(Some(OsStr::new("1"))));
        assert_eq!(
            enabled.iter().map(|&(site, _)| site).collect::<Vec<_>>(),
            [0x0b9_a36c, 0x0b9_a41c],
        );
        assert_eq!(cop_scanner_sites(cop_scanner_enabled(None)), enabled);
        for off in ["0", "false"] {
            assert!(cop_scanner_sites(cop_scanner_enabled(Some(OsStr::new(off)))).is_empty());
        }
        let stub = 0x0b9_b000;
        for &(site, expected) in enabled {
            let replacement = jump(site, stub, expected.len(), 0xe8).unwrap();
            for (call, target) in [(expected, START_VOICE), (replacement.as_slice(), stub)] {
                assert_eq!(call[0], 0xe8);
                let relative = i32::from_le_bytes(call[1..].try_into().unwrap());
                assert_eq!((site + call.len()).wrapping_add_signed(relative as isize), target);
            }
        }
    }

    #[test]
    fn cop_scanner_stub_only_overrides_the_dispatch_descriptor_when_ready() {
        let stub = 0x1000;
        let code = cop_scanner_start_code(stub, START_VOICE).unwrap();
        let gate = 2 + selector_code().len();
        assert_eq!(&code[gate..gate + 2], &[0x78, 8]); // negative route skips the store
        assert_eq!(&code[gate + 2..gate + 10], &[0x41, 0xc6, 0x81, 0x94, 3, 0, 0, 6]);
        assert_eq!(&code[gate + 10..gate + 13], &[0x58, 0x9d, 0xe9]);
        let tail_rel = i32::from_le_bytes(code[gate + 13..].try_into().unwrap());
        assert_eq!((stub + code.len()).wrapping_add_signed(tail_rel as isize), START_VOICE);
    }

    #[test]
    fn stereo_mixer_capture_downmixes_to_usb_channel_two() {
        #[repr(align(8))]
        struct TestGroup([u8; GROUP_CHANNELS + size_of::<u32>()]);

        let mut group = TestGroup([0; GROUP_CHANNELS + size_of::<u32>()]);
        let left: [f32; FRAME] = std::array::from_fn(|i| if i % 2 == 0 { 0.75 } else { -0.5 });
        let right: [f32; FRAME] = std::array::from_fn(|i| if i % 2 == 0 { -0.25 } else { 0.25 });
        let base = group.0.as_mut_ptr();
        let planes = unsafe { base.add(GROUP_BUFFERS).cast::<*const f32>() };
        let count = unsafe { base.add(GROUP_CHANNELS).cast::<u32>() };
        unsafe {
            planes.write(left.as_ptr());
            planes.add(1).write(std::ptr::null());
            count.write(0);
        }

        let _route = ROUTE_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let old_group = GROUP.swap(base as usize, Ordering::AcqRel);
        let old_selected = SELECTED.swap(6, Ordering::AcqRel);
        let old_gain = GAIN.swap(1.0_f32.to_bits(), Ordering::Relaxed);
        let old_logged = AUDIO_LOGGED.load(Ordering::Relaxed);
        let old_queue = std::mem::take(&mut *queue());

        unsafe { capture(base as usize) };
        let with_no_channels = queued();
        unsafe {
            count.write(2);
            capture(base as usize);
        }
        let with_missing_plane = queued();
        unsafe {
            planes.add(1).write(right.as_ptr());
            capture(base as usize);
        }
        let with_stereo = queued();
        let mut output = [0.0; FRAME * 4];
        for frame in output.chunks_exact_mut(4) {
            frame.copy_from_slice(&[0.0, 0.0, 0.5, -0.5]);
        }
        render(&mut output, 4);
        let remaining = queued();

        *queue() = old_queue;
        AUDIO_LOGGED.store(old_logged, Ordering::Relaxed);
        GAIN.store(old_gain, Ordering::Relaxed);
        SELECTED.store(old_selected, Ordering::Release);
        GROUP.store(old_group, Ordering::Release);

        assert_eq!((with_no_channels, with_missing_plane, with_stereo, remaining), (0, 0, FRAME, 0));
        let mut high_pass = HighPass::default();
        for (i, frame) in output.chunks_exact(4).enumerate() {
            let mono = (left[i] + right[i]) * 0.5;
            assert_eq!(frame, &[0.0, high_pass.process(mono, 1.0), 0.5, -0.5]);
        }
    }

    #[test]
    fn usb_speaker_output_preserves_trigger_and_motor_controls() {
        let mut report = [0; 47];
        report[0] = 0x0f;
        report[10] = 0x21;
        set_hid(&mut report, true);
        assert_eq!((report[0], report[7], report[10]), (0xaf, 0x30, 0x21));
        set_hid(&mut report, false);
        assert_eq!((report[7], report[10]), (0, 0x21));
    }
}
