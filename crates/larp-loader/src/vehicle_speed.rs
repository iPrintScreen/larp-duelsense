//! Restores the native driving limiter gate and samples its final pedal output.
//! Gate and output flow adapted from CG's DualSense PS5 Parity v1.2.
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::{ACTIVE, Lookup, PLAYER_VEHICLE, R2_EFFECT, RAW_R2, at, throttle};

const DRIVE_CALL: usize = 0x381_e39f;
const DRIVE: usize = 0x381_fd30;
const GATE_CALL: usize = 0x381_fee6;
const GATE_RESUME: usize = 0x381_ff77;
const COOLDOWN_RESUME: usize = 0x381_fef4;
const KILL_SWITCH: usize = 0x4fa_7490;
const VEHICLE_SLOT_18: usize = 0x505_72a0;
const SET_FLAG: usize = 0x1a7_b4d0;
const UPDATE_CONTROLS: usize = 0x2e1_6180;
const ROUTE_SPEED_CALL: usize = 0x2e1_6648;
const ROUTE_SPEED: usize = 0x312_05e0;
const SPEED_CONTROL_CALL: usize = 0x2e1_681c;
const SPEED_CONTROL: usize = 0x541_55c0;
const ROUTE_POINT_SIZE: usize = 0xa0;
const ROUTE_POINT_COUNT: usize = 0x15f0;
const ROUTE_NODE_ID: usize = 0x68;
const ROUTE_CURRENT_POINT: usize = 0x1684;
const ROUTE_PROGRESS: usize = 0x1690;
// The point array begins at +0x10 and ends at the count field.
const ROUTE_MAX_POINTS: i32 = ((ROUTE_POINT_COUNT - 0x10) / ROUTE_POINT_SIZE) as i32;
const DRIVER_CHECK: usize = 0x4fe_3840;
const VEHICLE_CHECK: usize = 0x4eb_36c0;
const LOCAL_PLAYER: usize = 0xab5_6e38;
const DRIVER: usize = 0x4eb_3750;
const TARGET_COMPONENT: usize = 0x4db_7a10;
const PHYSICS_COMPONENT: usize = 0x50b_b780;
const VELOCITY: usize = 0x4e4_0a00;

const DRIVE_BYTES: [u8; 5] = [0xe8, 0x8c, 0x19, 0, 0];
const ROUTE_SPEED_BYTES: [u8; 5] = [0xe8, 0x93, 0x9f, 0x30, 0x00];
const SPEED_CONTROL_BYTES: [u8; 5] = [0xe8, 0x9f, 0xed, 0x5f, 0x02];
const GATE_BYTES: [u8; 5] = [0xe8, 0xa5, 0x75, 0x78, 0x01];
const GATE_TAIL: [u8; 14] = [
    0x48, 0x89, 0xf9, 0x89, 0xae, 0x14, 0x01, 0x00, 0x00, 0xe8, 0x87, 0x62, 0x5f, 0xff,
];
const RESUME_BYTES: [u8; 9] = [0xc4, 0xc1, 0x7a, 0x10, 0x37, 0xc5, 0xf8, 0x57, 0xc0];

const NOTCH_NOMINAL: f32 = 0.70;
// Allow the measured Edge detent to sit slightly below its nominal travel.
const NOTCH_START: f32 = 0.69;
const NOTCH_RELEASE: f32 = 0.63;
const KICKDOWN: f32 = 0.88;
const BRAKE_REST_DEADZONE: f32 = 0.02;
const AUTO_BRAKE_MARGIN_MPS: f32 = 1.5;
const TAPER_BELOW_MPS: f32 = 2.5 / 3.6;
const TAPER_ABOVE_MPS: f32 = 1.0 / 3.6;
const MAINTENANCE_THROTTLE: f32 = 0.12;
const THROTTLE_RISE_PER_SECOND: f32 = 1.5;
const THROTTLE_FALL_PER_SECOND: f32 = 3.0;
const MAX_THROTTLE_STEP_SECONDS: f32 = 0.05;

type Drive = extern "system" fn(usize, usize, f32, f32, *mut f32, *mut f32, *mut f32);
type Velocity = extern "system" fn(usize, *mut Vector);
type SetFlag = extern "system" fn(usize, u32, u8);
type Update = extern "system" fn(usize);
type RouteSpeed = extern "system" fn(usize, u8, *mut f32);
type SpeedControl = extern "system" fn(usize, usize, f32, f32, u8, u8, u8);
type Check = extern "system" fn(usize, u8) -> u8;
type CheckId = extern "system" fn(u32, u8) -> u8;

#[repr(C, align(16))]
struct Vector([f32; 4]);

#[repr(C)]
struct Frame {
    gas: *mut f32,
    brake: *mut f32,
    auxiliary: *mut f32,
    acceleration: f32,
    braking: f32,
}

struct Settings {
    enabled: bool,
    diagnostics: bool,
}

static SETTINGS: OnceLock<Settings> = OnceLock::new();
static RESUME_AT: AtomicUsize = AtomicUsize::new(0);
static COOLDOWN_AT: AtomicUsize = AtomicUsize::new(0);
static ROUTE_HOLD_READY: AtomicBool = AtomicBool::new(false);

#[repr(u8)]
enum GateAction {
    Stock,
    Limit,
    WaitForRearm,
}

struct Interval {
    last: Option<Instant>,
    calls: u32,
}

static INTERVAL: Mutex<Interval> = Mutex::new(Interval {
    last: None,
    calls: 0,
});

#[derive(Clone, Copy)]
struct RouteSample {
    segment: usize,
    from_node: Option<u32>,
    to_node: Option<u32>,
    progress: f32,
    speed: Option<f32>,
}

#[derive(Clone, Copy)]
struct HoldState {
    vehicle: (usize, u32),
    throttle: Option<(Instant, f32)>,
}

thread_local! {
    static GATE_STATE: Cell<&'static str> = const { Cell::new("native gate not reached") };
    static CAPTURE_ROUTE: Cell<bool> = const { Cell::new(false) };
    static ROUTE_SAMPLE: Cell<Option<RouteSample>> = const { Cell::new(None) };
    static HOLD_STATE: Cell<Option<HoldState>> = const { Cell::new(None) };
    static HOLD_CONTROLS: Cell<Option<usize>> = const { Cell::new(None) };
    static UNCLAMPED_REQUEST: Cell<Option<f32>> = const { Cell::new(None) };
}

fn route_segment(current_point: i32, count: i32) -> Option<usize> {
    if !(2..=ROUTE_MAX_POINTS).contains(&count) {
        return None;
    }
    let next = current_point.checked_add(1)?.min(count - 1);
    (next > 0).then(|| (next - 1) as usize)
}

fn usable_speed(speed: f32) -> Option<f32> {
    (speed.is_finite() && speed >= 0.0 && speed < f32::MAX).then_some(speed)
}

extern "system" fn route_speed(route: usize, interpolate: u8, out: *mut f32) {
    at::<RouteSpeed>(ROUTE_SPEED)(route, interpolate, out);
    if !CAPTURE_ROUTE.get() || route == 0 || out.is_null() {
        return;
    }
    // SAFETY: the original helper just used this live route and initialized output.
    unsafe {
        let count = *((route + ROUTE_POINT_COUNT) as *const i32);
        let current = *((route + ROUTE_CURRENT_POINT) as *const i32);
        let Some(segment) = route_segment(current, count) else {
            return;
        };
        let node_id = |index| {
            let address = route + index * ROUTE_POINT_SIZE + ROUTE_NODE_ID;
            let packed = *(address as *const u32);
            // Lower 16 bits select the area. 0xffff is the title's invalid area.
            ((packed as u16) != u16::MAX).then_some(packed)
        };
        ROUTE_SAMPLE.set(Some(RouteSample {
            segment,
            from_node: node_id(segment),
            to_node: node_id(segment + 1),
            progress: *((route + ROUTE_PROGRESS) as *const f32),
            speed: usable_speed(*out),
        }));
    }
}

fn r2_detent() -> bool {
    let effect = R2_EFFECT.load(Ordering::Relaxed).to_le_bytes();
    effect[0] == 0x21 && (u16::from_le_bytes([effect[1], effect[2]]) & 0x3ff) == (1 << 7)
}

fn raw_r2() -> f32 {
    f32::from_bits(RAW_R2.load(Ordering::Relaxed))
}

fn hold_band(raw: f32, holding: bool) -> bool {
    let floor = if holding { NOTCH_RELEASE } else { NOTCH_START };
    (floor..KICKDOWN).contains(&raw)
}

fn resting_brake(braking: f32) -> f32 {
    if (0.0..=BRAKE_REST_DEADZONE).contains(&braking) {
        0.0
    } else {
        braking
    }
}

fn should_apply_auto_brake(speed: Option<f32>, target: f32) -> bool {
    speed.is_some_and(|speed| speed - target > AUTO_BRAKE_MARGIN_MPS)
}

fn tapered_throttle(acceleration: f32, overspeed: f32) -> f32 {
    let maintenance = acceleration.min(MAINTENANCE_THROTTLE);
    if overspeed <= 0.0 {
        let progress = (-overspeed / TAPER_BELOW_MPS).min(1.0);
        maintenance + (acceleration - maintenance) * progress
    } else {
        maintenance * (1.0 - overspeed / TAPER_ABOVE_MPS).max(0.0)
    }
}

fn slew_throttle(previous: f32, desired: f32, elapsed: Duration) -> f32 {
    let dt = elapsed.as_secs_f32().min(MAX_THROTTLE_STEP_SECONDS);
    desired.clamp(
        previous - THROTTLE_FALL_PER_SECOND * dt,
        previous + THROTTLE_RISE_PER_SECOND * dt,
    )
}

fn planar_speed(id: u32) -> Option<f32> {
    let physics = at::<Lookup>(PHYSICS_COMPONENT)(id);
    (physics != 0)
        .then(|| {
            let mut velocity = Vector([f32::NAN; 4]);
            at::<Velocity>(VELOCITY)(physics, &mut velocity);
            velocity.0[0].hypot(velocity.0[1])
        })
        .filter(|value| value.is_finite())
}

fn kickdown_pedals(raw: f32, acceleration: f32, braking: f32) -> bool {
    (KICKDOWN..=1.0).contains(&raw)
        && acceleration >= 0.80
        && acceleration <= 1.0
        && braking.is_finite()
        && braking <= 0.0
}

fn route_target(request: f32, route: Option<f32>) -> Option<f32> {
    let route = route.and_then(usable_speed).filter(|speed| *speed > 0.0)?;
    usable_speed(request)
        .filter(|speed| *speed > 0.0)
        .map(|speed| speed.min(route))
}

/// Clamp only the request made by our scoped native update, before the
/// game's existing speed controller computes gas and brake.
extern "system" fn speed_control(
    vehicle: usize,
    result: usize,
    current_request: f32,
    requested_speed: f32,
    first: u8,
    second: u8,
    third: u8,
) {
    let mut target = requested_speed;
    if let Some(controls) = HOLD_CONTROLS.get()
        && let Some(route_target) = route_target(
            requested_speed,
            ROUTE_SAMPLE.get().and_then(|route| route.speed),
        )
    {
        target = route_target;
        UNCLAMPED_REQUEST.set(Some(requested_speed));
        // SAFETY: this is the live controls object from our synchronous call
        // to its update. The original caller just stored the request here.
        unsafe { *((controls + 0xac) as *mut f32) = target };
    }
    at::<SpeedControl>(SPEED_CONTROL)(
        vehicle,
        result,
        current_request,
        target,
        first,
        second,
        third,
    );
}

fn switch(raw: Option<&str>) -> bool {
    raw.is_none_or(|raw| raw.trim() != "0")
}

/// Resolve only the local player's current vehicle while the player owns the driver seat.
unsafe fn local_vehicle(link: usize) -> Option<(usize, u32)> {
    if link == 0 {
        return None;
    }
    // SAFETY: the driving routine supplies a live link to its tagged vehicle.
    unsafe {
        let vehicle = *((link + 8) as *const usize) & !0xf;
        let player = *at::<*const usize>(LOCAL_PLAYER);
        if vehicle == 0 || player == 0 {
            return None;
        }
        let player_id = *((player + 0x9c) as *const u32);
        let holder = at::<Lookup>(PLAYER_VEHICLE)(player_id);
        if holder == 0
            || *((holder + 0x10) as *const u8) & 0x20 == 0
            || *((holder + 0x898) as *const usize) != vehicle
        {
            return None;
        }
        let id = *((vehicle + 0x9c) as *const u32);
        (at::<Lookup>(DRIVER)(id) == player).then_some((vehicle, id))
    }
}

fn eligible_pedals(acceleration: f32, braking: f32) -> bool {
    acceleration.is_finite()
        && (0.0..KICKDOWN).contains(&acceleration)
        && braking.is_finite()
        && braking <= 0.0
}

#[unsafe(naked)]
extern "system" fn gate_stub() {
    core::arch::naked_asm!(
        "sub rsp, 0x48",
        "mov [rsp + 0x20], r15",
        "mov [rsp + 0x28], r14",
        "mov [rsp + 0x30], rbx",
        "movss [rsp + 0x38], xmm7",
        "movss [rsp + 0x3c], xmm6",
        "mov rcx, rsi",
        "mov rdx, rdi",
        "lea r8, [rsp + 0x20]",
        "call {gate}",
        "add rsp, 0x48",
        "cmp al, {wait}",
        "je 3f",
        "cmp al, {limit}",
        "je 2f",
        "ret",
        "2:",
        "add rsp, 8",
        "jmp qword ptr [rip + {resume}]",
        "3:",
        // Reload the original controls argument, skipping only the timer write.
        "mov rcx, rdi",
        "add rsp, 8",
        "jmp qword ptr [rip + {cooldown}]",
        gate = sym gate,
        resume = sym RESUME_AT,
        cooldown = sym COOLDOWN_AT,
        limit = const GateAction::Limit as u8,
        wait = const GateAction::WaitForRearm as u8,
    )
}

extern "system" fn gate(state: usize, controls: usize, frame: &Frame) -> u8 {
    // Preserve the displaced title call. Scarlett discards its return value.
    at::<extern "system" fn() -> u8>(KILL_SWITCH)();
    // SAFETY: the stub passes the driving routine's live state and output slots.
    let (action, reason) = unsafe { engage(state, controls, frame) };
    GATE_STATE.set(reason);
    action as u8
}

unsafe fn engage(state: usize, controls: usize, frame: &Frame) -> (GateAction, &'static str) {
    let previous_hold = HOLD_STATE.take();
    if !ACTIVE.load(Ordering::Relaxed) {
        return (GateAction::Stock, "controller inactive");
    }
    if !eligible_pedals(frame.acceleration, frame.braking) {
        let reason = if frame.braking > 0.0 {
            "braking"
        } else if frame.acceleration >= KICKDOWN {
            "kickdown"
        } else {
            "invalid pedal value"
        };
        return (GateAction::Stock, reason);
    }
    // SAFETY: these fields and functions belong to the verified driving call.
    unsafe {
        let link = *((state + 8) as *const usize);
        let Some((vehicle, id)) = local_vehicle(link) else {
            return (GateAction::Stock, "not the local driver");
        };
        if *((link + 0x14d) as *const u8) != 1 {
            return (GateAction::Stock, "vehicle script gate closed");
        }
        if *((state + 0x28) as *const u8) != 0 {
            return (GateAction::Stock, "drive state gate closed");
        }
        let slot = at::<Lookup>(VEHICLE_SLOT_18)(id);
        if slot != 0 && *((slot + 0x12) as *const u8) & 0x10 != 0 {
            return (GateAction::Stock, "vehicle override");
        }
        if *((state + 0x114) as *const u32) != 0 {
            // Keep the original start time while all other conditions pass.
            // The title clears this timer at the start of the driving routine.
            return (GateAction::WaitForRearm, "rearm cooldown");
        }

        at::<SetFlag>(SET_FLAG)(controls, 0x20, 1);
        let previous_hold = previous_hold.filter(|hold| hold.vehicle == (vehicle, id));
        let hold = ROUTE_HOLD_READY.load(Ordering::Relaxed)
            && r2_detent()
            && hold_band(raw_r2(), previous_hold.is_some())
            && frame.acceleration > 0.0;
        let capture = hold || SETTINGS.get().is_some_and(|settings| settings.diagnostics);
        let previous_capture = CAPTURE_ROUTE.replace(capture);
        let previous_controls = HOLD_CONTROLS.replace(hold.then_some(controls));
        UNCLAMPED_REQUEST.set(None);
        ROUTE_SAMPLE.set(None);
        at::<Update>(UPDATE_CONTROLS)(controls);
        HOLD_CONTROLS.set(previous_controls);
        CAPTURE_ROUTE.set(previous_capture);
        let route_hold = UNCLAMPED_REQUEST.get().is_some();
        let mut throttle = None;
        // Use the native pedal path before continuing into the title's speed cap.
        if *((controls + 0x44) as *const u8) == 1 {
            let pedal = *((controls + 0x38) as *const f32);
            let flags = *((controls + 0x204) as *const u32);
            let bounded = flags & 0x20004 == 0
                && (at::<Check>(DRIVER_CHECK)(vehicle, 0) == 0
                    || at::<CheckId>(VEHICLE_CHECK)(id, 0) != 0);
            *frame.gas = if bounded && frame.acceleration < pedal {
                frame.acceleration
            } else {
                pedal
            };
            if route_hold {
                let target = *((controls + 0xac) as *const f32);
                let speed = planar_speed(id);
                let requested_brake = *((controls + 0x3c) as *const f32);
                if should_apply_auto_brake(speed, target)
                    && (0.0..=1.0).contains(&requested_brake)
                    && frame.brake.read().is_finite()
                {
                    *frame.brake = (*frame.brake).max(requested_brake);
                }
                if let Some(speed) = speed.filter(|_| target.is_finite()) {
                    let now = Instant::now();
                    // Use the steady pedal input so native gas oscillations do not feed back
                    // into the taper. Brake output takes precedence over the throttle ramp.
                    let output = if *frame.brake > 0.0 {
                        0.0
                    } else {
                        let desired = tapered_throttle(frame.acceleration, speed - target);
                        previous_hold
                            .and_then(|hold| hold.throttle)
                            .map_or(desired, |(last, previous)| {
                                slew_throttle(previous, desired, now.saturating_duration_since(last))
                                    .min(frame.acceleration)
                            })
                    };
                    *frame.gas = output;
                    throttle = Some((now, output));
                }
            }
            *frame.auxiliary = *frame.brake;
        }
        let reason = if route_hold {
            HOLD_STATE.set(Some(HoldState { vehicle: (vehicle, id), throttle }));
            "holding route speed"
        } else {
            "native gate active"
        };
        (GateAction::Limit, reason)
    }
}

extern "system" fn drive(
    state: usize,
    controls: usize,
    acceleration: f32,
    braking: f32,
    gas: *mut f32,
    brake: *mut f32,
    auxiliary: *mut f32,
) {
    GATE_STATE.set("native gate not reached");
    ROUTE_SAMPLE.set(None);
    UNCLAMPED_REQUEST.set(None);
    let braking_in = if ACTIVE.load(Ordering::Relaxed)
        && ROUTE_HOLD_READY.load(Ordering::Relaxed)
        && (0.0..=BRAKE_REST_DEADZONE).contains(&braking)
        && braking > 0.0
        && state != 0
        && r2_detent()
        // SAFETY: the original driving call owns the state and its link.
        && unsafe { local_vehicle(*((state + 8) as *const usize)).is_some() }
    {
        resting_brake(braking)
    } else {
        braking
    };
    let mut acceleration_in = acceleration;
    if ROUTE_HOLD_READY.load(Ordering::Relaxed)
        && ACTIVE.load(Ordering::Relaxed)
        && state != 0
        && controls != 0
        && r2_detent()
        && kickdown_pedals(raw_r2(), acceleration, braking_in)
    {
        // SAFETY: the original driving call owns the state and tagged link.
        unsafe {
            let link = *((state + 8) as *const usize);
            if let Some((_, id)) = local_vehicle(link)
                && *((link + 0x14d) as *const u8) == 1
                && *((state + 0x28) as *const u8) == 0
            {
                let slot = at::<Lookup>(VEHICLE_SLOT_18)(id);
                if slot == 0 || *((slot + 0x12) as *const u8) & 0x10 == 0 {
                    acceleration_in = 1.0;
                }
            }
        }
    }
    at::<Drive>(DRIVE)(
        state,
        controls,
        acceleration_in,
        braking_in,
        gas,
        brake,
        auxiliary,
    );
    if GATE_STATE.get() == "native gate not reached" {
        HOLD_STATE.set(None);
    }
    // SAFETY: the original routine has returned and the caller's slots are live.
    if SETTINGS.get().is_some_and(|settings| settings.diagnostics) {
        unsafe {
            sample(
                state,
                controls,
                acceleration,
                acceleration_in,
                braking,
                gas,
                brake,
            )
        };
    }
}

unsafe fn sample(
    state: usize,
    controls: usize,
    acceleration: f32,
    acceleration_in: f32,
    braking: f32,
    gas: *const f32,
    brake: *const f32,
) {
    if state == 0 || gas.is_null() || brake.is_null() {
        return;
    }
    // SAFETY: the fingerprinted call supplies a live driving state and outputs.
    unsafe {
        let Some((_, id)) = local_vehicle(*((state + 8) as *const usize)) else {
            return;
        };
        let now = Instant::now();
        let frame_calls = {
            let mut interval = INTERVAL.lock().unwrap_or_else(|error| error.into_inner());
            interval.calls = interval.calls.saturating_add(1);
            if interval
                .last
                .is_some_and(|last| now.saturating_duration_since(last) < Duration::from_secs(1))
            {
                return;
            }
            interval.last = Some(now);
            std::mem::take(&mut interval.calls)
        };
        let component = at::<Lookup>(TARGET_COMPONENT)(id);
        let target = (component != 0).then(|| *((component + 0x470) as *const f32));
        let target_status = match target {
            None => "missing component",
            Some(value) if value == f32::MAX => "unavailable sentinel",
            Some(value) if value.is_finite() && value > 0.0 => "valid",
            Some(_) => "invalid or zero",
        };
        let speed = planar_speed(id);
        let raw = raw_r2();
        let raw = raw.is_finite().then_some(raw);
        let effect = R2_EFFECT.load(Ordering::Relaxed).to_le_bytes();
        let trigger_mode = effect[0];
        let zones = u16::from_le_bytes([effect[1], effect[2]]) & 0x3ff;
        let trigger_zones = (trigger_mode == 0x21).then_some(zones);
        let gate_state = GATE_STATE.get();
        let mode = if SETTINGS.get().is_some_and(|settings| !settings.enabled) {
            "disabled"
        } else {
            gate_state
        };
        let route = ROUTE_SAMPLE.get();
        let route_segment_index = route.map(|route| route.segment);
        let route_from_node_id = route.and_then(|route| route.from_node);
        let route_to_node_id = route.and_then(|route| route.to_node);
        let route_progress = route.map(|route| route.progress);
        let route_speed_mps = route.and_then(|route| route.speed);
        let controls_pedal_updated = controls != 0 && *((controls + 0x44) as *const u8) == 1;
        let controls_0xac_mps = controls_pedal_updated.then(|| *((controls + 0xac) as *const f32));
        tracing::info!(vehicle_id = id, frame_calls, r2_raw = ?raw, r2 = throttle(),
            trigger_mode, trigger_zones = ?trigger_zones, notch_nominal = NOTCH_NOMINAL,
            kickdown = KICKDOWN, acceleration, acceleration_in, braking, rearm_timestamp = *((state + 0x114) as *const u32), target_0x470 = ?target,
            target_status, route_segment_index = ?route_segment_index,
            route_from_node_id = ?route_from_node_id, route_to_node_id = ?route_to_node_id,
            route_progress = ?route_progress, route_speed_mps = ?route_speed_mps,
            controls_0xac_mps = ?controls_0xac_mps, unclamped_request_mps = ?UNCLAMPED_REQUEST.get(),
            speed_mps = ?speed,
            throttle_out = *gas, brake_out = *brake,
            mode, "R2 speed limiter sample");
    }
}

/// Install only after the shared notch has verified its own build-specific call.
pub(super) unsafe fn install(base: usize, size: usize) {
    let settings = SETTINGS.get_or_init(|| Settings {
        enabled: switch(std::env::var("LARP_DS_SPEED_LIMITER").ok().as_deref()),
        diagnostics: switch(std::env::var("LARP_DS_SPEED_DIAGNOSTICS").ok().as_deref()),
    });
    if LOCAL_PLAYER + size_of::<usize>() > size {
        return;
    }
    let mut native_gate_installed = false;
    if settings.enabled {
        let signature_matches = [
            (GATE_CALL + GATE_BYTES.len(), &GATE_TAIL[..]),
            (GATE_RESUME, &RESUME_BYTES[..]),
        ]
        .into_iter()
        .all(|(site, expected)| {
            site + expected.len() <= size
                && unsafe { std::slice::from_raw_parts((base + site) as *const u8, expected.len()) }
                    == expected
        });
        if signature_matches {
            RESUME_AT.store(base + GATE_RESUME, Ordering::Release);
            COOLDOWN_AT.store(base + COOLDOWN_RESUME, Ordering::Release);
            match unsafe {
                crate::detour::call_site(
                    base + GATE_CALL,
                    &GATE_BYTES,
                    gate_stub as *const () as usize,
                )
            } {
                Ok(()) => {
                    native_gate_installed = true;
                    tracing::info!("R2 speed limiter: native road limiter gate installed");
                }
                Err(error) => tracing::warn!(%error, "R2 speed limiter: native gate unavailable"),
            }
        } else {
            tracing::warn!("R2 speed limiter: native driving signature mismatch");
        }
    }
    if !settings.diagnostics && !native_gate_installed {
        return;
    }
    if let Err(error) = unsafe {
        crate::detour::call_site(base + DRIVE_CALL, &DRIVE_BYTES, drive as *const () as usize)
    } {
        tracing::warn!(%error, "R2 speed limiter: scoped drive hook unavailable");
        return;
    }
    tracing::info!(
        enabled = settings.enabled,
        diagnostics = settings.diagnostics,
        "R2 speed limiter: scoped drive hook installed"
    );
    if let Err(error) = unsafe {
        crate::detour::call_site(
            base + ROUTE_SPEED_CALL,
            &ROUTE_SPEED_BYTES,
            route_speed as *const () as usize,
        )
    } {
        tracing::warn!(%error, "R2 speed limiter: route speed hook unavailable");
        return;
    }
    if native_gate_installed {
        match unsafe {
            crate::detour::call_site(
                base + SPEED_CONTROL_CALL,
                &SPEED_CONTROL_BYTES,
                speed_control as *const () as usize,
            )
        } {
            Ok(()) => {
                ROUTE_HOLD_READY.store(true, Ordering::Release);
                tracing::info!("R2 speed limiter: unscaled route hold and kickdown installed");
            }
            Err(error) => {
                tracing::warn!(%error, "R2 speed limiter: native speed request hook unavailable")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_pedals_use_game_acceleration_and_kickdown() {
        assert!(eligible_pedals(0.69, 0.0));
        assert!(eligible_pedals(0.87, 0.0));
        assert!(!eligible_pedals(0.88, 0.0));
        assert!(!eligible_pedals(0.70, 0.1));
        assert!(!eligible_pedals(f32::NAN, 0.0));
        assert!(!eligible_pedals(0.70, f32::NAN));
    }

    #[test]
    fn signatures_reach_original_calls() {
        for (site, bytes, target) in [
            (DRIVE_CALL, DRIVE_BYTES, DRIVE),
            (ROUTE_SPEED_CALL, ROUTE_SPEED_BYTES, ROUTE_SPEED),
            (SPEED_CONTROL_CALL, SPEED_CONTROL_BYTES, SPEED_CONTROL),
            (GATE_CALL, GATE_BYTES, KILL_SWITCH),
        ] {
            let rel = i32::from_le_bytes(bytes[1..].try_into().unwrap());
            assert_eq!(
                (site + bytes.len()).wrapping_add_signed(rel as isize),
                target
            );
        }
    }

    #[test]
    fn route_segment_matches_native_indexing_and_rejects_invalid_routes() {
        assert_eq!(route_segment(-1, 8), None);
        assert_eq!(route_segment(0, 8), Some(0));
        assert_eq!(route_segment(3, 8), Some(3));
        assert_eq!(route_segment(7, 8), Some(6));
        assert_eq!(route_segment(0, 1), None);
        assert_eq!(route_segment(0, ROUTE_MAX_POINTS + 1), None);
        assert_eq!(route_segment(i32::MAX, 8), None);
        assert_eq!(usable_speed(0.0), Some(0.0));
        assert_eq!(usable_speed(f32::MAX), None);
    }

    #[test]
    fn hold_uses_unscaled_route_speed_and_keeps_stricter_limits() {
        assert_eq!(route_target(31.88, Some(23.63)), Some(23.63));
        assert_eq!(route_target(15.0, Some(23.63)), Some(15.0));
        assert_eq!(route_target(31.88, None), None);
        assert_eq!(route_target(31.88, Some(0.0)), None);
        assert_eq!(route_target(31.88, Some(f32::MAX)), None);
        assert_eq!(route_target(-2.0, Some(23.63)), None);
    }

    #[test]
    fn hold_band_has_separate_engage_and_release_thresholds() {
        assert!(!hold_band(0.68, false));
        assert!(hold_band(0.69, false));
        assert!(hold_band(0.68, true));
        assert!(hold_band(0.63, true));
        assert!(!hold_band(0.629, true));
        assert!(!hold_band(0.88, true));
        assert!(!hold_band(f32::NAN, true));
    }

    #[test]
    fn resting_brake_rejects_noise_without_hiding_a_pedal_press() {
        for noise in [0.0, 1.0 / 255.0, 1.0 / 32767.0, 0.02] {
            assert_eq!(resting_brake(noise), 0.0);
            assert!(eligible_pedals(0.70, resting_brake(noise)));
        }
        assert_eq!(resting_brake(0.021), 0.021);
        assert!(!eligible_pedals(0.70, resting_brake(0.021)));
        assert!(!eligible_pedals(0.70, resting_brake(f32::NAN)));
    }

    #[test]
    fn minor_overspeed_coasts_before_automatic_braking() {
        assert!(!should_apply_auto_brake(None, 20.0));
        assert!(!should_apply_auto_brake(Some(19.0), 20.0));
        assert!(!should_apply_auto_brake(Some(21.5), 20.0));
        assert!(should_apply_auto_brake(Some(21.6), 20.0));
    }

    #[test]
    fn throttle_tapers_monotonically_through_target_speed() {
        let pedal = 0.75;
        let samples = [-1.0, -TAPER_BELOW_MPS, -0.4, -0.2, 0.0, 0.1, TAPER_ABOVE_MPS, 0.5];
        let outputs = samples.map(|overspeed| tapered_throttle(pedal, overspeed));
        assert_eq!(outputs[0], pedal);
        assert_eq!(outputs[4], MAINTENANCE_THROTTLE);
        assert_eq!(outputs[7], 0.0);
        assert!(outputs.windows(2).all(|pair| pair[0] >= pair[1]));

        let dt = Duration::from_millis(16);
        let mut output = MAINTENANCE_THROTTLE;
        for overspeed in [0.01, -0.01, 0.01, -0.01].into_iter().cycle().take(24) {
            let desired = tapered_throttle(pedal, overspeed);
            let next = slew_throttle(output, desired, dt);
            assert!((0.11..0.14).contains(&next));
            output = next;
        }
        let falling = slew_throttle(pedal, 0.0, dt);
        let rising = slew_throttle(0.0, pedal, dt);
        assert!((falling - 0.702).abs() < 0.0001);
        assert!((rising - 0.024).abs() < 0.0001);
    }

    #[test]
    fn kickdown_requires_physical_r2_and_an_unbraked_acceleration_request() {
        assert!(kickdown_pedals(0.88, 0.85, 0.0));
        assert!(!kickdown_pedals(0.87, 0.85, 0.0));
        assert!(!kickdown_pedals(0.90, 0.0, 0.0));
        assert!(!kickdown_pedals(0.90, 0.85, 0.1));
    }

    #[test]
    fn diagnostics_default_on_and_allow_explicit_disable() {
        assert!(switch(None));
        assert!(switch(Some("1")));
        assert!(!switch(Some(" 0 ")));
    }
}
