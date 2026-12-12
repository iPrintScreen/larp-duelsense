//! Host pads through SDL3's gamepad API: XInput's pads, and those XInput
//! does not see, the DualShock 4 and the DualSense over USB and Bluetooth.
//! `SDL3.dll` is loaded at run time from the folder `LARP_SDL_PATH` names,
//! else from beside the executable; without it, or when SDL's gamepads do
//! not start, the pads come from XInput (`super::host`). The keyboard is
//! read as with XInput (`host::keys`).
//!
//! One thread owns SDL. It starts it, then every [`TICK`] updates the pads,
//! opens those that came and closes those that went, writes each slot's
//! state into a snapshot, and applies the motor speeds the title asked for.
//! [`Sdl::pad`] reads the snapshot and never calls SDL. Pads take the lowest
//! free slot in the order SDL lists them (the order they connected); a slot
//! is free again when its pad goes. A pad beyond the slots gets one when
//! one is free.
//!
//! SDL has no packet number: the thread counts the changes of each pad's
//! state it sees, and that count stands in for XInput's in the counters and
//! the edge lines ([`super::Packets`]): it rises by more than one between
//! two polls when the pad changed more than once between them.
//!
//! SDL's video subsystem is not started, so SDL makes no window to show;
//! its joystick code makes message-only windows, which no enumeration of
//! windows lists.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::mpsc::{RecvTimeoutError, SyncSender};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
};

use super::{
    A, B, DOWN, KeyState, LEFT, LEFT_SHOULDER, LEFT_STICK, MENU, PADS, Packets, PadState, RIGHT,
    RIGHT_SHOULDER, RIGHT_STICK, Rumbler, Source, UP, VIEW, X, Y, host, lock,
};

/// The thread's period. XInput is read at each poll (`super::POLL`, 8 ms);
/// a snapshot is at most this much older than SDL's state when a poll
/// reads it.
const TICK: Duration = Duration::from_millis(1);
/// How long the hub's start waits for SDL to start before it gives up on it.
const START_WAIT: Duration = Duration::from_secs(10);
/// SDL runs a rumble for a duration; the title, as XInput, sets a speed
/// that holds until the next. A speed is sent for this long and sent again
/// after [`RUMBLE_RESEND`] (SDL then only moves its end), so it holds until
/// the title changes it, and ends by itself should this thread stop.
const RUMBLE_HOLD_MS: u32 = 2000;
const RUMBLE_RESEND: Duration = Duration::from_secs(1);
/// A trigger at least this far down (of 32767) counts as down in the edge
/// lines: half way, as XInput's 128 of 255.
const TRIGGER_DOWN: i16 = 16384;

const SDL_INIT_GAMEPAD: u32 = 0x2000;

/// `SDL_GamepadButton` by position (south: Xbox A, PlayStation cross), and
/// our bit for it. Touchpad click (20) maps to `VIEW` alongside Back (4),
/// matching native PlayStation HID (`super::playstation`). Not given to the
/// title: guide, paddles, misc.
const BUTTONS: [(c_int, u32); 15] = [
    (0, A), // south
    (1, B), // east
    (2, X), // west
    (3, Y), // north
    (4, VIEW),
    (6, MENU), // start
    (7, LEFT_STICK),
    (8, RIGHT_STICK),
    (9, LEFT_SHOULDER),
    (10, RIGHT_SHOULDER),
    (11, UP),
    (12, DOWN),
    (13, LEFT),
    (14, RIGHT),
    (20, VIEW), // touchpad click
];
/// `SDL_GamepadAxis`: left x and y, right x and y, left and right trigger.
const AXES: usize = 6;

/// SDL's hints for a process that is not SDL's app, set before it starts
/// (`SDL_hints.h`).
const HINTS: [(&CStr, &CStr); 3] = [
    // SDL would set the system timer to 1 ms for the process: the title's
    // timing would then differ with SDL3.dll there or not.
    (c"SDL_TIMER_RESOLUTION", c"0"),
    // SDL would turn SIGINT and SIGTERM into a quit event nobody here reads
    // (documented for POSIX; set wherever).
    (c"SDL_NO_SIGNAL_HANDLERS", c"1"),
    // The pads are read whatever window has focus, as XInput reads them;
    // focus is the layer's to judge (the keyboard's).
    (c"SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", c"1"),
];

/// Hints that keep SDL away from Sony's pads (its HIDAPI drivers and its
/// gamepad list), so the layer's own HID reader (`playstation.rs`) owns them:
/// only that reader sends the title's adaptive-trigger effects, light bar and
/// PS5 rumble. SDL would otherwise read them first and the HID reader would
/// stand aside (larpcity/larp's docs: "Not with SDL3.dll").
const PS_TO_HID_HINTS: [(&CStr, &CStr); 3] = [
    (c"SDL_JOYSTICK_HIDAPI_PS4", c"0"),
    (c"SDL_JOYSTICK_HIDAPI_PS5", c"0"),
    (
        c"SDL_GAMECONTROLLER_IGNORE_DEVICES",
        c"0x054C/0x05C4,0x054C/0x09CC,0x054C/0x0BA0,0x054C/0x0CE6,0x054C/0x0DF2",
    ),
];

/// SDL owns PlayStation pads by default. Set LARP_DS_SDL=0 for native HID.
fn ps_pads_to_hid() -> bool {
    static USE_HID: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        super::playstation::mode() != super::playstation::Mode::Off
            && std::env::var("LARP_DS_SDL").is_ok_and(|v| v.trim() == "0")
    });
    *USE_HID
}

const SDL_IDLE: u8 = 0;
const SDL_RUNNING: u8 = 1;
const SDL_STOP_REQUESTED: u8 = 2;
static SDL_OUTPUT: AtomicU8 = AtomicU8::new(SDL_IDLE);

/// Ask the SDL owner thread to release hardware effects before process exit.
pub(super) fn stop_dualsense() -> bool {
    if SDL_OUTPUT.compare_exchange(
        SDL_RUNNING, SDL_STOP_REQUESTED, Ordering::AcqRel, Ordering::Acquire,
    ).is_err() {
        return false;
    }
    let deadline = Instant::now() + Duration::from_millis(250);
    while SDL_OUTPUT.load(Ordering::Acquire) == SDL_STOP_REQUESTED && Instant::now() < deadline {
        std::thread::sleep(TICK);
    }
    SDL_OUTPUT.load(Ordering::Acquire) == SDL_IDLE
}

type Gamepad = *mut c_void;
type Export = unsafe extern "system" fn() -> isize;

/// The SDL functions used, with their signatures from SDL 3.4's headers.
macro_rules! api {
    ($($field:ident: $name:literal => $ty:ty,)*) => {
        struct Api {
            $($field: $ty,)*
        }

        impl Api {
            fn bind(find: impl Fn(&CStr) -> Result<Export, String>) -> Result<Api, String> {
                Ok(Api {
                    $($field: {
                        let f = find($name)?;
                        // SAFETY: SDL's export of that name, of that signature.
                        unsafe { std::mem::transmute::<Export, $ty>(f) }
                    },)*
                })
            }
        }
    };
}

api! {
    get_version: c"SDL_GetVersion" => unsafe extern "C" fn() -> c_int,
    set_main_ready: c"SDL_SetMainReady" => unsafe extern "C" fn(),
    set_hint: c"SDL_SetHint" => unsafe extern "C" fn(*const c_char, *const c_char) -> bool,
    init: c"SDL_Init" => unsafe extern "C" fn(u32) -> bool,
    quit: c"SDL_Quit" => unsafe extern "C" fn(),
    get_error: c"SDL_GetError" => unsafe extern "C" fn() -> *const c_char,
    free: c"SDL_free" => unsafe extern "C" fn(*mut c_void),
    set_joystick_events_enabled: c"SDL_SetJoystickEventsEnabled" => unsafe extern "C" fn(bool),
    set_gamepad_events_enabled: c"SDL_SetGamepadEventsEnabled" => unsafe extern "C" fn(bool),
    update_gamepads: c"SDL_UpdateGamepads" => unsafe extern "C" fn(),
    get_gamepads: c"SDL_GetGamepads" => unsafe extern "C" fn(*mut c_int) -> *mut u32,
    open_gamepad: c"SDL_OpenGamepad" => unsafe extern "C" fn(u32) -> Gamepad,
    close_gamepad: c"SDL_CloseGamepad" => unsafe extern "C" fn(Gamepad),
    gamepad_connected: c"SDL_GamepadConnected" => unsafe extern "C" fn(Gamepad) -> bool,
    gamepad_connection: c"SDL_GetGamepadConnectionState" => unsafe extern "C" fn(Gamepad) -> c_int,
    get_gamepad_name: c"SDL_GetGamepadName" => unsafe extern "C" fn(Gamepad) -> *const c_char,
    get_gamepad_button: c"SDL_GetGamepadButton" => unsafe extern "C" fn(Gamepad, c_int) -> bool,
    get_gamepad_axis: c"SDL_GetGamepadAxis" => unsafe extern "C" fn(Gamepad, c_int) -> i16,
    get_gamepad_vendor: c"SDL_GetGamepadVendor" => unsafe extern "C" fn(Gamepad) -> u16,
    get_gamepad_product: c"SDL_GetGamepadProduct" => unsafe extern "C" fn(Gamepad) -> u16,
    get_touch_finger: c"SDL_GetGamepadTouchpadFinger" => unsafe extern "C" fn(Gamepad, c_int, c_int, *mut bool, *mut f32, *mut f32, *mut f32) -> bool,
    send_gamepad_effect: c"SDL_SendGamepadEffect" => unsafe extern "C" fn(Gamepad, *const c_void, c_int) -> bool,
    rumble_gamepad: c"SDL_RumbleGamepad" => unsafe extern "C" fn(Gamepad, u16, u16, u32) -> bool,
}

impl Api {
    /// `SDL3.dll` from `LARP_SDL_PATH`'s folder or the executable's, and its
    /// path.
    fn load() -> Result<(Api, PathBuf), String> {
        let folder = match std::env::var_os("LARP_SDL_PATH").filter(|p| !p.is_empty()) {
            Some(folder) => PathBuf::from(folder),
            None => std::env::current_exe()
                .map_err(|e| format!("no SDL3.dll: the executable's folder is not known ({e})"))?
                .parent()
                .map(PathBuf::from)
                .unwrap_or_default(),
        };
        let path = folder.join("SDL3.dll");
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: a terminated path.
        let module = unsafe { LoadLibraryW(wide.as_ptr()) };
        if module.is_null() {
            return Err(format!(
                "SDL3.dll not loaded from {} ({}; LARP_SDL_PATH names its folder)",
                path.display(),
                std::io::Error::last_os_error()
            ));
        }
        let api = Api::bind(|name| {
            // SAFETY: a loaded module and a terminated name.
            unsafe { GetProcAddress(module, name.as_ptr().cast()) }
                .ok_or_else(|| format!("{} has no {}", path.display(), name.to_string_lossy()))
        })?;
        Ok((api, path))
    }

    /// SDL's message for the last error on this thread.
    fn error(&self) -> String {
        // SAFETY: SDL's own string, valid until its next call on this thread.
        unsafe { text((self.get_error)()) }
    }

    /// The pads SDL lists now, in the order they connected; `None` when SDL
    /// fails to say.
    fn gamepads(&self) -> Option<Vec<u32>> {
        let mut count = 0;
        // SAFETY: room for the count.
        let list = unsafe { (self.get_gamepads)(&mut count) };
        if list.is_null() {
            return None;
        }
        // SAFETY: SDL's array of `count` ids, freed with SDL_free.
        let ids = unsafe { std::slice::from_raw_parts(list, count.max(0) as usize) }.to_vec();
        // SAFETY: as above.
        unsafe { (self.free)(list.cast()) };
        Some(ids)
    }
}

/// A C string of SDL's, or "" for none.
///
/// # Safety
/// `s` is null or a terminated string.
unsafe fn text(s: *const c_char) -> String {
    if s.is_null() {
        String::new()
    } else {
        // SAFETY: the caller's.
        unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned()
    }
}

fn is_playstation_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("dualsense")
        || lower.contains("dualshock")
        || lower.contains("playstation")
        || lower.contains("ps5")
        || lower.contains("ps4")
        || lower.contains("sony")
}

/// A slot's pad as the poll reads it.
#[derive(Clone, Copy)]
struct Snapshot {
    state: PadState,
    /// What is down, in [`Packets`]' layout.
    down: u32,
    /// The changes of the slot's state the thread has seen.
    changes: u32,
    /// Whether this pad is a PlayStation controller (DualSense / DualShock 4).
    is_playstation: bool,
}

/// Between the thread and the source.
struct Shared {
    pads: Mutex<[Option<Snapshot>; PADS]>,
    /// The motor speeds the title asked for last per slot (low, high) that
    /// the thread has not sent yet.
    rumble: Mutex<[Option<(u16, u16)>; PADS]>,
    hid_slots: Mutex<[u64; PADS]>,
}

/// The source: SDL's pads, the keyboard as with XInput.
pub(super) struct Sdl {
    shared: Arc<Shared>,
    packets: Packets,
    hid_pads: Vec<(u64, PadState)>,
}

impl Source for Sdl {
    fn pad(&mut self, slot: usize) -> Option<PadState> {
        let snapshots = *lock(&self.shared.pads);
        if slot == 0 {
            self.hid_pads.clear();
            if ps_pads_to_hid() && !snapshots.iter().flatten().any(|pad| pad.is_playstation) {
                super::playstation::pads_into(&mut self.hid_pads);
            }
            let mut owners = lock(&self.shared.hid_slots);
            for (index, owner) in owners.iter_mut().enumerate() {
                if snapshots[index].is_some() || !self.hid_pads.iter().any(|&(id, _)| id == *owner) {
                    *owner = 0;
                }
            }
        }
        if let Some(pad) = snapshots[slot] {
            lock(&self.shared.hid_slots)[slot] = 0;
            self.packets.read(slot, pad.changes, pad.down, &pad.state);
            return Some(pad.state);
        }

        self.packets.gone(slot);
        let mut owners = lock(&self.shared.hid_slots);
        let (id, state) = super::playstation::hid_for_slot(slot, &self.hid_pads, |index| owners[index])?;
        owners[slot] = id;
        Some(state)
    }

    fn keys(&mut self) -> Vec<KeyState> {
        host::keys()
    }

    /// Leaves the speeds for the thread, which owns SDL.
    fn rumbler(&self) -> Rumbler {
        let shared = self.shared.clone();
        Box::new(move |slot, low, high| {
            let id = lock(&shared.hid_slots)[slot];
            if id == 0 {
                lock(&shared.rumble)[slot] = Some((low, high));
            } else {
                super::playstation::rumble(id, low, high);
            }
        })
    }
}

/// Starts SDL on a thread of its own and, once its gamepads run and the pads
/// there are open, the source over them; why not, when it does not start.
pub(super) fn start() -> Result<Box<dyn Source>, String> {
    let shared = Arc::new(Shared {
        pads: Mutex::new([None; PADS]),
        rumble: Mutex::new([None; PADS]),
        hid_slots: Mutex::new([0; PADS]),
    });
    // Unbuffered: a thread that starts after the wait gave up finds no one
    // to tell, and stops SDL.
    let (ready, started) = std::sync::mpsc::sync_channel(0);
    let theirs = shared.clone();
    std::thread::spawn(move || {
        larp_tracy::thread_name("gameinput: sdl");
        run(ready, &theirs);
    });
    match started.recv_timeout(START_WAIT) {
        Ok(Ok(what)) => {
            tracing::info!("host pads: from {what}");
            Ok(Box::new(Sdl {
                shared,
                packets: Packets::default(),
                hid_pads: Vec::new(),
            }))
        }
        Ok(Err(why)) => Err(why),
        Err(RecvTimeoutError::Timeout) => Err(format!(
            "SDL's gamepads did not start within {} s",
            START_WAIT.as_secs()
        )),
        Err(RecvTimeoutError::Disconnected) => Err("SDL's thread ended before SDL started".into()),
    }
}

/// SDL loaded, its hints set and its gamepads started.
fn sdl() -> Result<(Api, String), String> {
    let (api, path) = Api::load()?;
    // SAFETY: SDL's functions, called on the one thread that calls SDL, with
    // terminated strings.
    unsafe {
        // SDL_Init refuses a process whose entry point is not SDL's without it.
        (api.set_main_ready)();
        for (name, value) in HINTS {
            (api.set_hint)(name.as_ptr(), value.as_ptr());
        }
        if ps_pads_to_hid() {
            for (name, value) in PS_TO_HID_HINTS {
                (api.set_hint)(name.as_ptr(), value.as_ptr());
            }
            tracing::info!("host pads: PlayStation pads left to the HID reader (adaptive triggers, light bar, rumble); LARP_DS_SDL=1 gives them to SDL");
        }
        if !(api.init)(SDL_INIT_GAMEPAD) {
            let why = api.error();
            (api.quit)();
            return Err(format!("SDL's gamepads did not start: {why}"));
        }
        // Nothing reads SDL's events here: the state is read from the pads.
        (api.set_joystick_events_enabled)(false);
        (api.set_gamepad_events_enabled)(false);
    }
    // SAFETY: as above.
    let version = unsafe { (api.get_version)() };
    let what = format!(
        "SDL {}.{}.{} ({})",
        version / 1_000_000,
        version / 1000 % 1000,
        version % 1000,
        path.display()
    );
    Ok((api, what))
}

// Report layout and motor scaling adapted from CG's DualSense PS5 Parity 1.1 (GPL-3.0-or-later).
fn dualsense_effect(
    motors: (u16, u16),
    triggers: super::playstation::Triggers,
    light: [u8; 3],
    speaker: Option<bool>,
    player_active: bool,
) -> [u8; 47] {
    let mut effect = [0; 47];
    // Compatible vibration, with the bit that disables USB audio haptics clear.
    effect[0] = 0x01;
    effect[1] = 0x44;
    let motor_byte = |level: u16| ((u32::from(level) * 0xff01) >> 24) as u8;
    effect[2] = motor_byte(motors.1);
    effect[3] = motor_byte(motors.0);
    if triggers.right[0] != 0 {
        effect[0] |= 0x04;
        effect[10..21].copy_from_slice(&triggers.right);
    }
    if triggers.left[0] != 0 {
        effect[0] |= 0x08;
        effect[21..32].copy_from_slice(&triggers.left);
    }
    super::playstation::set_player_indicator(&mut effect, player_active);
    effect[44..47].copy_from_slice(&light);
    if let Some(enabled) = speaker {
        super::speaker::set_hid(&mut effect, enabled);
    }
    effect
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct DualSenseOutput {
    motors: (u16, u16),
    light: [u8; 3],
    speaker: Option<bool>,
}

const SDL_JOYSTICK_CONNECTION_WIRED: c_int = 1;

mod weapon_names;

struct DualSense {
    wired: bool,
    motors: (u16, u16),
    sent: super::playstation::Triggers,
    output: Option<DualSenseOutput>,
    tracker: super::touchpad::TouchpadTracker,
    pulse: Option<(u32, Instant)>,
    retry_after: Option<Instant>,
    logged_weapon_input: Option<(Option<u32>, bool, bool)>,
}

impl DualSense {
    fn new(wired: bool) -> Self {
        Self {
            wired,
            motors: (0, 0),
            // Force the first packet to release any effects left from a prior run.
            sent: super::playstation::Triggers { left: [0xff; 11], right: [0xff; 11] },
            output: None,
            tracker: super::touchpad::TouchpadTracker::new(),
            pulse: None,
            retry_after: None,
            logged_weapon_input: None,
        }
    }

    fn touch(&mut self, api: &Api, gamepad: Gamepad, raw: &mut Raw) {
        use super::touchpad::{self, TouchFrame, TouchPackets, TouchPoint};
        let mode = touchpad::mode();
        if mode == touchpad::TouchpadMode::Off {
            return;
        }
        let (width, height) = (1920, 1080);
        let points = std::array::from_fn(|finger| {
            let (mut down, mut x, mut y) = (false, 0.0_f32, 0.0_f32);
            // SAFETY: SDL owns this open device on the polling thread.
            let ok = unsafe {
                (api.get_touch_finger)(gamepad, 0, finger as c_int, &mut down, &mut x, &mut y, std::ptr::null_mut())
            };
            (ok && down && x.is_finite() && y.is_finite()).then(|| TouchPoint {
                id: finger as u8,
                x: (x.clamp(0.0, 1.0) * f32::from(width - 1)) as u16,
                y: (y.clamp(0.0, 1.0) * f32::from(height - 1)) as u16,
            })
        });
        let mut packets = TouchPackets::default();
        packets.push(TouchFrame { width, height, points });
        let clicked = unsafe { (api.get_gamepad_button)(gamepad, 20) };
        let now = Instant::now();
        let out = self.tracker.update(
            mode, &packets, clicked,
            crate::mapmouse::is_map_active(),
            false, now,
        );
        if out.map_pan != [0.0, 0.0] {
            crate::mapmouse::on_touchpad_drag(out.map_pan[0], out.map_pan[1]);
        }
        if out.map_zoom != 0 {
            crate::mapmouse::on_touchpad_zoom(out.map_zoom);
        }
        if out.click_as_menu {
            raw.buttons = (raw.buttons & !VIEW) | MENU;
        }
        if out.clear_pulse || self.pulse.is_some_and(|(_, end)| now >= end) {
            self.pulse = None;
        }
        if out.pulse_buttons != 0 {
            self.pulse = Some((out.pulse_buttons, now + touchpad::PULSE_DURATION));
        }
        if let Some((buttons, _)) = self.pulse {
            raw.buttons |= buttons;
        }
    }
}

/// A pad SDL opened, in a slot.
struct Pad {
    id: u32,
    gamepad: Gamepad,
    name: String,
    raw: Raw,
    dualsense: Option<DualSense>,
    /// The speeds being held, and when they were last sent.
    rumble: Option<((u16, u16), Instant)>,
}

/// A pad's state as SDL gives it: our button bits, the axes.
#[derive(Clone, Copy, Default, PartialEq)]
struct Raw {
    buttons: u32,
    axes: [i16; AXES],
}

fn buttons_from(mut pressed: impl FnMut(c_int) -> bool) -> u32 {
    BUTTONS
        .iter()
        .filter(|&&(button, _)| pressed(button))
        .fold(0, |all, (_, bit)| all | bit)
}

impl Raw {
    fn read(api: &Api, gamepad: Gamepad) -> Raw {
        // SAFETY: an open gamepad and SDL's button and axis numbers.
        unsafe {
            Raw {
                buttons: buttons_from(|button| (api.get_gamepad_button)(gamepad, button)),
                axes: std::array::from_fn(|axis| (api.get_gamepad_axis)(gamepad, axis as c_int)),
            }
        }
    }

    /// Raw values, no dead zone, as XInput's (`host::convert`): sticks -1
    /// to 1 with up positive (SDL's y is positive down), triggers 0 to 1.
    fn state(&self) -> PadState {
        let [
            left_x,
            left_y,
            right_x,
            right_y,
            left_trigger,
            right_trigger,
        ] = self.axes.map(f32::from);
        let stick = |v: f32| (v / 32767.0).clamp(-1.0, 1.0);
        let trigger = |v: f32| (v / 32767.0).clamp(0.0, 1.0);
        PadState {
            buttons: self.buttons,
            left_trigger: trigger(left_trigger),
            right_trigger: trigger(right_trigger),
            left_x: stick(left_x),
            left_y: stick(-left_y),
            right_x: stick(right_x),
            right_y: stick(-right_y),
        }
    }

    /// What is down, in [`Packets`]' layout: XInput's button bits, the
    /// triggers past half way above them.
    fn down(&self) -> u32 {
        u32::from(host::xinput_buttons(self.buttons))
            | u32::from(self.axes[4] >= TRIGGER_DOWN) << 16
            | u32::from(self.axes[5] >= TRIGGER_DOWN) << 17
    }
}

/// What the thread keeps across ticks.
struct Thread<'a> {
    api: Api,
    shared: &'a Shared,
    pads: [Option<Pad>; PADS],
    /// Per slot, the changes of its state seen, a pad coming counting as
    /// one: it only rises, whichever pad is in the slot.
    changes: [u32; PADS],
    /// Pads SDL did not open, not tried again while it lists them.
    refused: Vec<u32>,
    /// SDL refused a rumble (said once).
    rumble_refused: bool,
    effect_refused: bool,
    speaker_owner: Option<u32>,
    sdl_connected: Option<bool>,
}

/// The thread that owns SDL: starts it, tells `ready` how it went, then
/// ticks for as long as the process runs.
fn run(ready: SyncSender<Result<String, String>>, shared: &Shared) {
    let (api, what) = match sdl() {
        Ok(started) => started,
        Err(why) => {
            let _ = ready.send(Err(why));
            return;
        }
    };
    let mut thread = Thread {
        api,
        shared,
        pads: [const { None }; PADS],
        changes: [0; PADS],
        refused: Vec::new(),
        rumble_refused: false,
        effect_refused: false,
        speaker_owner: None,
        sdl_connected: None,
    };
    // The first poll sees the pads there are.
    thread.tick();
    if ready.send(Ok(what)).is_err() {
        thread.stop();
        return;
    }
    if !ps_pads_to_hid() {
        SDL_OUTPUT.store(SDL_RUNNING, Ordering::Release);
    }
    loop {
        std::thread::sleep(TICK);
        if SDL_OUTPUT.load(Ordering::Acquire) == SDL_STOP_REQUESTED {
            thread.stop();
            SDL_OUTPUT.store(SDL_IDLE, Ordering::Release);
            break;
        }
        thread.tick();
    }
}

impl Thread<'_> {
    fn tick(&mut self) {
        pump();
        // SAFETY: SDL's call, on its thread.
        unsafe { (self.api.update_gamepads)() };
        self.plug();
        if !ps_pads_to_hid() && super::playstation::mode() != super::playstation::Mode::Off {
            let connected = self.pads.iter().flatten().any(|pad| pad.dualsense.is_some());
            if self.sdl_connected != Some(connected) {
                super::playstation::set_sdl_connected(connected);
                self.sdl_connected = Some(connected);
            }
        }
        self.read();
        self.rumble();
    }

    /// Closes the pads that went, opens those that came.
    fn plug(&mut self) {
        let Some(listed) = self.api.gamepads() else {
            return;
        };
        for slot in 0..PADS {
            let Some(pad) = &self.pads[slot] else {
                continue;
            };
            // SAFETY: an open gamepad.
            if listed.contains(&pad.id) && unsafe { (self.api.gamepad_connected)(pad.gamepad) } {
                continue;
            }
            tracing::info!(slot, "host pads: disconnected: {}", pad.name);
            // SAFETY: an open gamepad, closed once.
            unsafe { (self.api.close_gamepad)(pad.gamepad) };
            self.pads[slot] = None;
            lock(&self.shared.pads)[slot] = None;
        }
        self.refused.retain(|id| listed.contains(id));
        for id in listed {
            if self.refused.contains(&id) || self.pads.iter().flatten().any(|p| p.id == id) {
                continue;
            }
            let Some(slot) = self.pads.iter().position(Option::is_none) else {
                return;
            };
            // SAFETY: an id SDL listed.
            let gamepad = unsafe { (self.api.open_gamepad)(id) };
            if gamepad.is_null() {
                tracing::warn!(
                    id,
                    "host pads: SDL did not open a pad, it is left out: {}",
                    self.api.error()
                );
                self.refused.push(id);
                continue;
            }
            // SAFETY: an open gamepad; its name or null.
            let name = unsafe { text((self.api.get_gamepad_name)(gamepad)) };
            let is_playstation = is_playstation_name(&name);
            tracing::info!(slot, is_playstation, "host pads: connected: {name}");
            let sony = unsafe {
                super::playstation::Sony::of(
                    (self.api.get_gamepad_vendor)(gamepad), (self.api.get_gamepad_product)(gamepad),
                )
            };
            let dualsense = (!ps_pads_to_hid()
                && super::playstation::mode() != super::playstation::Mode::Off
                && sony == Some(super::playstation::Sony::DualSense))
                .then(|| {
                    // SAFETY: SDL just opened the gamepad on this thread.
                    let connection = unsafe { (self.api.gamepad_connection)(gamepad) };
                    let wired = connection == SDL_JOYSTICK_CONNECTION_WIRED;
                    tracing::info!(slot, connection, wired, "DualSense: SDL audio transport");
                    DualSense::new(wired)
                });
            if dualsense.is_some() {
                tracing::info!(slot, "DualSense: using SDL for buttons, touchpad and effects");
            }
            let raw = Raw::read(&self.api, gamepad);
            self.pads[slot] = Some(Pad {
                id,
                gamepad,
                name,
                raw,
                dualsense,
                rumble: None,
            });
            self.changes[slot] = self.changes[slot].wrapping_add(1);
            lock(&self.shared.pads)[slot] = Some(Snapshot {
                state: raw.state(),
                down: raw.down(),
                changes: self.changes[slot],
                is_playstation,
            });
        }
    }

    /// The open pads' states into the snapshot.
    fn read(&mut self) {
        let mut changed = [None; PADS];
        let mut recorded_r2 = false;
        for (slot, pad) in self.pads.iter_mut().enumerate() {
            let Some(pad) = pad else {
                continue;
            };
            let mut raw = Raw::read(&self.api, pad.gamepad);
            if let Some(ds) = &mut pad.dualsense {
                if !recorded_r2 {
                    larp_loader::vehicle_notch::record_r2(raw.state().right_trigger);
                    recorded_r2 = true;
                }
                // On DualSense, Back is Create. Keep only the touchpad's View mapping.
                if unsafe { !(self.api.get_gamepad_button)(pad.gamepad, 20) } {
                    raw.buttons &= !VIEW;
                }
                ds.touch(&self.api, pad.gamepad, &mut raw);
            }
            if raw != pad.raw {
                pad.raw = raw;
                self.changes[slot] = self.changes[slot].wrapping_add(1);
                changed[slot] = Some(Snapshot {
                    state: raw.state(),
                    down: raw.down(),
                    changes: self.changes[slot],
                    is_playstation: is_playstation_name(&pad.name),
                });
            }
        }
        if changed.iter().any(Option::is_some) {
            let mut snapshot = lock(&self.shared.pads);
            for (slot, pad) in changed.into_iter().enumerate() {
                if pad.is_some() {
                    snapshot[slot] = pad;
                }
            }
        }
    }

    /// Sends the speeds the title asked for, and again those held (a request
    /// for an empty slot is dropped, as XInput's fails); 0, 0 stops.
    fn rumble(&mut self) {
        use super::speaker;

        let asked = std::mem::take(&mut *lock(&self.shared.rumble));
        // The audio path owns one USB endpoint. Give its speaker to the
        // first wired DualSense, and leave other pads' routes alone.
        let speaker_target = if speaker::wants_hid() {
            self.pads
                .iter()
                .flatten()
                .find(|pad| pad.dualsense.as_ref().is_some_and(|ds| ds.wired))
                .map(|pad| pad.id)
        } else {
            None
        };
        if self.speaker_owner.is_some() && self.speaker_owner != speaker_target {
            self.speaker_owner = None;
            speaker::hid_ready(false);
        }
        let mut first_dualsense = true;
        for (slot, pad) in self.pads.iter_mut().enumerate() {
            let Some(pad) = pad else {
                continue;
            };
            if let Some(ds) = &mut pad.dualsense {
                let report_diagnostics = std::mem::replace(&mut first_dualsense, false);
                use super::playstation;
                if let Some(motors) = asked[slot] {
                    ds.motors = motors;
                }
                let (wanted, decision) = playstation::trigger_update();
                let weapon_input = if report_diagnostics && playstation::log_triggers() {
                    let weapon_hash = crate::vehicle::equipped_weapon_hash();
                    let aim_input = pad.raw.axes[4] >= TRIGGER_DOWN;
                    let fire_input = pad.raw.axes[5] >= TRIGGER_DOWN;
                    let context = (weapon_hash, aim_input, fire_input);
                    if ds.logged_weapon_input != Some(context) {
                        tracing::info!(
                            pad = pad.id,
                            weapon_hash = ?weapon_hash.map(|hash| format!("0x{hash:08x}")),
                            weapon_name = ?weapon_hash.and_then(weapon_names::lookup),
                            aim_input,
                            fire_input,
                            requested_l2 = ?wanted.left,
                            requested_r2 = ?wanted.right,
                            "adaptive triggers: weapon/input context changed (SDL)"
                        );
                        ds.logged_weapon_input = Some(context);
                    }
                    Some(context)
                } else {
                    ds.logged_weapon_input = None;
                    None
                };
                let speaker_on = speaker_target == Some(pad.id);
                let output = DualSenseOutput {
                    motors: ds.motors,
                    light: playstation::lightbar().unwrap_or([0; 3]),
                    speaker: ds.wired.then_some(speaker_on),
                };
                let speaker_needs_enable = speaker_on
                    && (self.speaker_owner != Some(pad.id) || !speaker::is_hid_ready());
                if (ds.output == Some(output) && ds.sent == wanted && !speaker_needs_enable)
                    || ds.retry_after.is_some_and(|deadline| Instant::now() < deadline)
                {
                    continue;
                }
                let outgoing = playstation::resolve_trigger_transition(ds.sent, wanted);
                let effect = dualsense_effect(output.motors, outgoing, output.light, output.speaker, true);
                // SAFETY: SDL owns the gamepad and copies the complete effects block.
                if unsafe { (self.api.send_gamepad_effect)(pad.gamepad, effect.as_ptr().cast(), effect.len() as c_int) } {
                    if playstation::log_triggers() {
                        for (trigger, previous, current, payload) in [
                            ("L2", ds.sent.left, wanted.left, outgoing.left),
                            ("R2", ds.sent.right, wanted.right, outgoing.right),
                        ] {
                            if previous != current && payload[0] != 0 {
                                let (weapon_hash, aim_input, fire_input) = weapon_input
                                    .map_or((None, None, None), |(hash, aim, fire)| (hash, Some(aim), Some(fire)));
                                tracing::info!(pad = pad.id, trigger, mode = payload[0], ?payload,
                                    weapon_hash = ?weapon_hash.map(|hash| format!("0x{hash:08x}")),
                                    weapon_name = ?weapon_hash.and_then(weapon_names::lookup),
                                    ?aim_input, ?fire_input,
                                    "adaptive triggers: HID payload changed (SDL)");
                                decision.log(trigger, payload);
                            }
                        }
                    }
                    if report_diagnostics {
                        larp_loader::vehicle_notch::record_r2_effect(outgoing.right);
                    }
                    ds.sent = wanted;
                    ds.output = Some(output);
                    if speaker_needs_enable {
                        self.speaker_owner = Some(pad.id);
                        speaker::hid_ready(true);
                        tracing::info!(slot, "DualSense: controller speaker enabled over SDL USB");
                    }
                    ds.retry_after = None;
                } else {
                    ds.retry_after = Some(Instant::now() + Duration::from_millis(50));
                    if !self.effect_refused {
                        self.effect_refused = true;
                        tracing::warn!(slot, "DualSense: SDL refused an effect: {}", self.api.error());
                    }
                }
                continue;
            }
            let held = pad
                .rumble
                .filter(|(_, sent)| sent.elapsed() >= RUMBLE_RESEND)
                .map(|(speeds, _)| speeds);
            let Some(speeds @ (low, high)) = asked[slot].or(held) else {
                continue;
            };
            let stop = speeds == (0, 0);
            // SAFETY: an open gamepad.
            let sent = unsafe {
                (self.api.rumble_gamepad)(
                    pad.gamepad,
                    low,
                    high,
                    if stop { 0 } else { RUMBLE_HOLD_MS },
                )
            };
            if !sent && !self.rumble_refused {
                self.rumble_refused = true;
                tracing::warn!(
                    slot,
                    "host pads: SDL refused a rumble, the pad stays still: {}",
                    self.api.error()
                );
            }
            pad.rumble = (!stop).then(|| (speeds, Instant::now()));
        }
    }

    /// Closes the pads and stops SDL.
    fn stop(&mut self) {
        if self.speaker_owner.take().is_some() {
            super::speaker::hid_ready(false);
        }
        for pad in self.pads.iter_mut().filter_map(Option::take) {
            if let Some(ds) = &pad.dualsense {
                let off = super::playstation::effect_off();
                let effect = dualsense_effect(
                    (0, 0), super::playstation::Triggers { left: off, right: off }, [0; 3],
                    ds.wired.then_some(false),
                    false,
                );
                // SAFETY: still open and on the SDL owner thread.
                unsafe { (self.api.send_gamepad_effect)(pad.gamepad, effect.as_ptr().cast(), effect.len() as c_int) };
            }
            // SAFETY: an open gamepad, closed once.
            unsafe { (self.api.close_gamepad)(pad.gamepad) };
        }
        // SAFETY: SDL's call, on the thread that started it.
        unsafe { (self.api.quit)() };
    }
}

/// The messages of this thread's windows: any window SDL made on it gets
/// them here, as an app's event loop would give them.
fn pump() {
    // SAFETY: room for a message; a message taken is handed on as is.
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sdl_effect_keeps_usb_haptics_enabled_and_carries_both_triggers() {
        let mut right = [0u8; 11];
        right[..4].copy_from_slice(&[0x25, 0x44, 0, 1]);
        let left = super::super::playstation::effect_off();
        let report = super::dualsense_effect(
            (u16::MAX, 0), super::super::playstation::Triggers { left, right }, [1, 2, 3], None, true,
        );
        assert_eq!(report[..4], [0x0d, 0x54, 0, 255]);
        assert_eq!((report[8], report[43]), (0, 0x04));
        assert_eq!(report[10..21], right);
        assert_eq!(report[21..32], left);
        assert_eq!(report[44..47], [1, 2, 3]);
    }

    #[test]
    fn sdl_usb_speaker_fields_preserve_haptics_and_triggers() {
        let off = super::super::playstation::effect_off();
        let triggers = super::super::playstation::Triggers { left: off, right: off };
        let make = |speaker| dualsense_effect((u16::MAX, 0), triggers, [1, 2, 3], speaker, true);
        let wireless = make(None);
        let disabled = make(Some(false));
        let enabled = make(Some(true));

        assert_eq!(wireless[0], 0x0d);
        assert_eq!(disabled[0], 0x8d);
        assert_eq!(enabled[0], 0xad);
        assert_eq!((disabled[5], disabled[7]), (0, 0));
        assert_eq!((enabled[5], enabled[7]), (0x64, 0x30));
        for report in [disabled, enabled] {
            assert_eq!(report[0] & 0x02, 0);
            assert_eq!(report[1..4], wireless[1..4]);
            assert_eq!(report[10..32], wireless[10..32]);
            assert_eq!(report[44..47], wireless[44..47]);
        }
    }

    #[test]
    fn touchpad_click_and_back_both_map_to_view() {
        const SDL_GAMEPAD_BUTTON_BACK: c_int = 4;
        const SDL_GAMEPAD_BUTTON_TOUCHPAD: c_int = 20;

        assert_eq!(buttons_from(|b| b == SDL_GAMEPAD_BUTTON_TOUCHPAD), VIEW);
        assert_eq!(buttons_from(|b| b == SDL_GAMEPAD_BUTTON_BACK), VIEW);
        assert_eq!(
            buttons_from(|b| b == SDL_GAMEPAD_BUTTON_TOUCHPAD || b == SDL_GAMEPAD_BUTTON_BACK),
            VIEW
        );

        let raw = Raw {
            buttons: buttons_from(|b| b == SDL_GAMEPAD_BUTTON_TOUCHPAD),
            axes: [0; AXES],
        };
        assert_eq!(raw.state().buttons, VIEW);
        // XINPUT_GAMEPAD_BACK (0x0020) is reflected in edge-line `down()`.
        assert_eq!(raw.down(), 0x0020);
    }

    #[test]
    fn unmapped_sdl_buttons_do_not_leak_bits() {
        // Guide (5), Misc1 (15), Paddles (16..=19), Misc2+ (21..=25).
        assert_eq!(buttons_from(|b| matches!(b, 5 | 15..=19 | 21..=25)), 0);
        assert_eq!(buttons_from(|b| b == 0 || b == 6 || b == 20), A | MENU | VIEW);
    }
}
