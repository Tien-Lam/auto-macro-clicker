use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant},
};

#[cfg(windows)]
use std::sync::atomic::AtomicU8;

use gilrs::{EventType, Gilrs};
use parking_lot::{Mutex, RwLock};
use tauri::{AppHandle, Emitter};

use crate::model::{
    EmergencyStopHotkeyStatus, GamepadInfo, HotkeyRegistrationStatus, MacroProfile, TriggerFired,
    TriggerSpec,
};
use crate::playback::PlaybackRuntime;

pub const DEFAULT_EMERGENCY_STOP_HOTKEY: &str = "Ctrl+Alt+Esc";
const MAX_HOTKEY_BINDINGS: usize = 256;
const SUPPORTED_GAMEPAD_BUTTONS: &[&str] = &[
    "South",
    "East",
    "North",
    "West",
    "C",
    "Z",
    "LeftTrigger",
    "LeftTrigger2",
    "RightTrigger",
    "RightTrigger2",
    "Select",
    "Start",
    "Mode",
    "LeftThumb",
    "RightThumb",
    "DPadUp",
    "DPadDown",
    "DPadLeft",
    "DPadRight",
    "Unknown",
];

#[derive(Clone)]
pub struct TriggerRuntime {
    hotkeys: HotkeyRuntime,
    gamepads: GamepadRuntime,
}

impl TriggerRuntime {
    pub fn new(
        app: AppHandle,
        emergency_stop_tx: mpsc::Sender<u64>,
        emergency_signal_epoch: Arc<AtomicU64>,
        emergency_generation: Arc<AtomicU64>,
        emergency_commit_gate: Arc<Mutex<()>>,
        playback: PlaybackRuntime,
    ) -> Self {
        let gamepad_emergency_epoch = emergency_signal_epoch.clone();
        Self {
            hotkeys: HotkeyRuntime::new(
                app.clone(),
                emergency_stop_tx,
                emergency_signal_epoch,
                emergency_generation,
                emergency_commit_gate,
                playback,
            ),
            gamepads: GamepadRuntime::new(app, gamepad_emergency_epoch),
        }
    }

    pub fn refresh(&self, macros: &[MacroProfile]) -> Result<(), String> {
        let mut hotkeys = Vec::new();
        let mut gamepads = Vec::new();

        for macro_profile in macros {
            match &macro_profile.trigger {
                TriggerSpec::Hotkey { combo } if !combo.trim().is_empty() => {
                    hotkeys.push(HotkeyBinding {
                        macro_id: macro_profile.id.clone(),
                        combo: combo.clone(),
                    });
                }
                TriggerSpec::GamepadButton { device, button } if !button.trim().is_empty() => {
                    gamepads.push(GamepadBinding {
                        macro_id: macro_profile.id.clone(),
                        device: device.clone(),
                        button: button.clone(),
                    });
                }
                _ => {}
            }
        }

        validate_hotkey_binding_count(hotkeys.len())?;
        let hotkey_result = self.hotkeys.refresh(hotkeys);
        self.gamepads.refresh(gamepads);
        hotkey_result
    }

    pub fn list_gamepads(&self) -> Vec<GamepadInfo> {
        self.gamepads.list_gamepads()
    }

    pub fn emergency_stop_hotkey_status(&self) -> EmergencyStopHotkeyStatus {
        self.hotkeys.emergency_stop_hotkey_status()
    }

    pub fn hotkey_registration_statuses(&self) -> Vec<HotkeyRegistrationStatus> {
        self.hotkeys.registration_statuses()
    }

    pub fn ensure_emergency_stop_available(&self) -> Result<(), String> {
        ensure_emergency_stop_available(&self.emergency_stop_hotkey_status())
    }

    pub fn validate_profile(&self, macro_profile: &MacroProfile) -> Result<(), String> {
        validate_trigger(&macro_profile.trigger)
    }
}

fn validate_hotkey_binding_count(count: usize) -> Result<(), String> {
    if count <= MAX_HOTKEY_BINDINGS {
        Ok(())
    } else {
        Err(format!(
            "too many global hotkey triggers: {count}; V1 supports at most {MAX_HOTKEY_BINDINGS}"
        ))
    }
}

fn ensure_emergency_stop_available(status: &EmergencyStopHotkeyStatus) -> Result<(), String> {
    if status.registered {
        return Ok(());
    }

    Err(format!(
        "native input is disabled because emergency stop {} is unavailable: {}",
        status.hotkey,
        status
            .error
            .as_deref()
            .unwrap_or("hotkey is not registered")
    ))
}

pub fn validate_trigger(trigger: &TriggerSpec) -> Result<(), String> {
    match trigger {
        TriggerSpec::Manual => Ok(()),
        TriggerSpec::Hotkey { combo } => {
            if combo.trim().is_empty() {
                Err("hotkey trigger must include a key combination".into())
            } else {
                validate_hotkey_combo(combo)
            }
        }
        TriggerSpec::GamepadButton { device, button } => {
            if device.as_ref().is_some_and(|value| value.trim().is_empty()) {
                return Err("gamepad device must be non-empty or null".into());
            }
            if button.trim().is_empty() {
                return Err("gamepad trigger must include a button".into());
            }
            if !SUPPORTED_GAMEPAD_BUTTONS
                .iter()
                .any(|supported| supported.eq_ignore_ascii_case(button.trim()))
            {
                return Err(format!("unsupported gamepad button '{button}'"));
            }
            Ok(())
        }
    }
}

#[derive(Clone)]
struct HotkeyBinding {
    macro_id: String,
    combo: String,
}

#[derive(Clone)]
struct GamepadBinding {
    macro_id: String,
    device: Option<String>,
    button: String,
}

#[derive(Clone)]
struct GamepadRuntime {
    bindings: Arc<RwLock<Vec<GamepadBinding>>>,
    devices: Arc<RwLock<Vec<GamepadInfo>>>,
}

impl GamepadRuntime {
    fn new(app: AppHandle, emergency_epoch: Arc<AtomicU64>) -> Self {
        let runtime = Self {
            bindings: Arc::new(RwLock::new(Vec::new())),
            devices: Arc::new(RwLock::new(Vec::new())),
        };

        spawn_gamepad_thread(
            app,
            runtime.bindings.clone(),
            runtime.devices.clone(),
            emergency_epoch,
        );
        runtime
    }

    fn refresh(&self, bindings: Vec<GamepadBinding>) {
        *self.bindings.write() = bindings;
    }

    fn list_gamepads(&self) -> Vec<GamepadInfo> {
        self.devices.read().clone()
    }
}

fn spawn_gamepad_thread(
    app: AppHandle,
    bindings: Arc<RwLock<Vec<GamepadBinding>>>,
    devices: Arc<RwLock<Vec<GamepadInfo>>>,
    emergency_epoch: Arc<AtomicU64>,
) {
    thread::spawn(move || {
        let mut gilrs = match Gilrs::new() {
            Ok(gilrs) => gilrs,
            Err(error) => {
                let _ = app.emit("error", format!("gamepad support unavailable: {error}"));
                return;
            }
        };
        let mut last_device_refresh = Instant::now() - Duration::from_secs(10);

        loop {
            if last_device_refresh.elapsed() >= Duration::from_secs(2) {
                let next_devices = gilrs
                    .gamepads()
                    .map(|(id, gamepad)| GamepadInfo {
                        id: format!("{id:?}"),
                        name: gamepad.name().to_string(),
                        power: Some(format!("{:?}", gamepad.power_info())),
                    })
                    .collect();
                *devices.write() = next_devices;
                last_device_refresh = Instant::now();
            }

            loop {
                let trigger_generation = emergency_epoch.load(Ordering::SeqCst);
                let Some(event) = gilrs.next_event() else {
                    break;
                };
                if let EventType::ButtonPressed(button, _) = event.event {
                    let button_name = format!("{button:?}");
                    let device_id = format!("{:?}", event.id);
                    let device_name = gilrs.gamepad(event.id).name().to_string();
                    let bindings = bindings.read().clone();

                    for binding in bindings {
                        let device_matches = binding.device.as_ref().is_none_or(|expected| {
                            expected == &device_id || expected == &device_name
                        });
                        if device_matches && binding.button.eq_ignore_ascii_case(&button_name) {
                            let _ = app.emit(
                                "trigger:fired",
                                TriggerFired {
                                    macro_id: binding.macro_id,
                                    source: format!("gamepad:{button_name}"),
                                    generation: trigger_generation,
                                },
                            );
                        }
                    }
                }
            }

            thread::sleep(Duration::from_millis(16));
        }
    });
}

#[cfg(windows)]
#[derive(Clone)]
struct HotkeyRuntime {
    tx: mpsc::Sender<HotkeyCommand>,
    emergency_stop_status: Arc<RwLock<EmergencyStopHotkeyStatus>>,
    registration_statuses: Arc<RwLock<Vec<HotkeyRegistrationStatus>>>,
    emergency_generation: Arc<AtomicU64>,
}

#[cfg(windows)]
enum HotkeyCommand {
    Refresh {
        bindings: Vec<HotkeyBinding>,
        reply_tx: mpsc::Sender<Result<(), String>>,
        state: Arc<AtomicU8>,
    },
}

#[cfg(windows)]
const REFRESH_PENDING: u8 = 0;
#[cfg(windows)]
const REFRESH_PROCESSING: u8 = 1;
#[cfg(windows)]
const REFRESH_CANCELLED: u8 = 2;

#[cfg(windows)]
#[derive(Clone)]
struct EmergencyStopSignal {
    tx: mpsc::Sender<u64>,
    signal_epoch: Arc<AtomicU64>,
    generation: Arc<AtomicU64>,
    commit_gate: Arc<Mutex<()>>,
    playback: PlaybackRuntime,
}

#[cfg(windows)]
impl HotkeyRuntime {
    fn new(
        app: AppHandle,
        emergency_stop_tx: mpsc::Sender<u64>,
        emergency_signal_epoch: Arc<AtomicU64>,
        emergency_generation: Arc<AtomicU64>,
        emergency_commit_gate: Arc<Mutex<()>>,
        playback: PlaybackRuntime,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel();
        let emergency_stop_status = Arc::new(RwLock::new(EmergencyStopHotkeyStatus {
            hotkey: DEFAULT_EMERGENCY_STOP_HOTKEY.to_string(),
            generation: 0,
            registered: false,
            error: Some("emergency stop hotkey has not been registered yet".into()),
        }));
        let registration_statuses = Arc::new(RwLock::new(Vec::new()));
        let thread_emergency_generation = emergency_generation.clone();
        let emergency_stop = EmergencyStopSignal {
            tx: emergency_stop_tx,
            signal_epoch: emergency_signal_epoch,
            generation: thread_emergency_generation,
            commit_gate: emergency_commit_gate,
            playback,
        };
        thread::spawn({
            let status = emergency_stop_status.clone();
            let registration_statuses = registration_statuses.clone();
            move || {
                hotkey_thread(
                    app,
                    rx,
                    emergency_stop,
                    status,
                    registration_statuses,
                    ready_tx,
                )
            }
        });

        if ready_rx.recv_timeout(Duration::from_secs(2)).is_err() {
            *emergency_stop_status.write() = EmergencyStopHotkeyStatus {
                hotkey: DEFAULT_EMERGENCY_STOP_HOTKEY.to_string(),
                generation: emergency_generation.load(Ordering::SeqCst),
                registered: false,
                error: Some("timed out while registering emergency stop hotkey".into()),
            };
        }

        Self {
            tx,
            emergency_stop_status,
            registration_statuses,
            emergency_generation,
        }
    }

    fn refresh(&self, bindings: Vec<HotkeyBinding>) -> Result<(), String> {
        let (reply_tx, reply_rx) = mpsc::channel();
        let state = Arc::new(AtomicU8::new(REFRESH_PENDING));
        self.tx
            .send(HotkeyCommand::Refresh {
                bindings,
                reply_tx,
                state: state.clone(),
            })
            .map_err(|error| format!("failed to update hotkeys: {error}"))?;
        match reply_rx.recv_timeout(Duration::from_secs(2)) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err("hotkey worker exited while updating hotkeys".into())
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if cancel_refresh_if_pending(&state) {
                    Err("timed out while updating hotkeys; queued refresh was cancelled".into())
                } else {
                    reply_rx
                        .recv()
                        .map_err(|_| "hotkey worker exited while updating hotkeys".to_string())?
                }
            }
        }
    }

    fn emergency_stop_hotkey_status(&self) -> EmergencyStopHotkeyStatus {
        let mut status = self.emergency_stop_status.read().clone();
        status.generation = self.emergency_generation.load(Ordering::SeqCst);
        status
    }

    fn registration_statuses(&self) -> Vec<HotkeyRegistrationStatus> {
        self.registration_statuses.read().clone()
    }
}

#[cfg(not(windows))]
#[derive(Clone)]
struct HotkeyRuntime;

#[cfg(not(windows))]
impl HotkeyRuntime {
    fn new(
        _app: AppHandle,
        _emergency_stop_tx: mpsc::Sender<u64>,
        _emergency_signal_epoch: Arc<AtomicU64>,
        _emergency_generation: Arc<AtomicU64>,
        _emergency_commit_gate: Arc<Mutex<()>>,
        _playback: PlaybackRuntime,
    ) -> Self {
        Self
    }

    fn refresh(&self, _bindings: Vec<HotkeyBinding>) -> Result<(), String> {
        Ok(())
    }

    fn emergency_stop_hotkey_status(&self) -> EmergencyStopHotkeyStatus {
        EmergencyStopHotkeyStatus {
            hotkey: DEFAULT_EMERGENCY_STOP_HOTKEY.to_string(),
            generation: 0,
            registered: false,
            error: Some("global emergency stop is only implemented on Windows in v1".into()),
        }
    }

    fn registration_statuses(&self) -> Vec<HotkeyRegistrationStatus> {
        Vec::new()
    }
}

#[cfg(windows)]
fn hotkey_thread(
    app: AppHandle,
    rx: mpsc::Receiver<HotkeyCommand>,
    emergency_stop: EmergencyStopSignal,
    emergency_stop_status: Arc<RwLock<EmergencyStopHotkeyStatus>>,
    registration_statuses: Arc<RwLock<Vec<HotkeyRegistrationStatus>>>,
    ready_tx: mpsc::Sender<()>,
) {
    use std::{mem::zeroed, ptr::null_mut};
    use windows_sys::Win32::UI::{
        Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey},
        WindowsAndMessaging::{PeekMessageW, MSG, PM_NOREMOVE, WM_USER},
    };

    unsafe {
        let mut queue_msg = zeroed::<MSG>();
        PeekMessageW(&mut queue_msg, null_mut(), WM_USER, WM_USER, PM_NOREMOVE);
    }

    const EMERGENCY_STOP_ID: i32 = 1;
    const MACRO_HOTKEY_START_ID: i32 = 1000;

    let mut registered: HashMap<i32, HotkeyBinding> = HashMap::new();
    let mut emergency_stop_registered = false;
    let initial_status = match parse_hotkey(DEFAULT_EMERGENCY_STOP_HOTKEY) {
        Ok(parsed) => unsafe {
            if RegisterHotKey(null_mut(), EMERGENCY_STOP_ID, parsed.modifiers, parsed.vk) == 0 {
                EmergencyStopHotkeyStatus {
                    hotkey: DEFAULT_EMERGENCY_STOP_HOTKEY.to_string(),
                    generation: 0,
                    registered: false,
                    error: Some(format!(
                        "{} could not be registered: {}",
                        DEFAULT_EMERGENCY_STOP_HOTKEY,
                        std::io::Error::last_os_error()
                    )),
                }
            } else {
                emergency_stop_registered = true;
                EmergencyStopHotkeyStatus {
                    hotkey: DEFAULT_EMERGENCY_STOP_HOTKEY.to_string(),
                    generation: 0,
                    registered: true,
                    error: None,
                }
            }
        },
        Err(error) => EmergencyStopHotkeyStatus {
            hotkey: DEFAULT_EMERGENCY_STOP_HOTKEY.to_string(),
            generation: 0,
            registered: false,
            error: Some(format!(
                "{} is not a valid emergency stop hotkey: {error}",
                DEFAULT_EMERGENCY_STOP_HOTKEY
            )),
        },
    };
    *emergency_stop_status.write() = initial_status.clone();
    if let Some(error) = &initial_status.error {
        let _ = app.emit("error", format!("emergency stop unavailable: {error}"));
    }
    let _ = app.emit("emergency-stop:status", initial_status);
    let _ = ready_tx.send(());

    let mut next_id = MACRO_HOTKEY_START_ID;

    loop {
        process_hotkey_messages(
            &app,
            &registered,
            emergency_stop_registered,
            &emergency_stop,
            EMERGENCY_STOP_ID,
        );

        if let Ok(command) = rx.try_recv() {
            match command {
                HotkeyCommand::Refresh {
                    bindings,
                    reply_tx,
                    state,
                } => {
                    if !begin_refresh_if_pending(&state) {
                        let _ = reply_tx.send(Err("hotkey refresh was cancelled".into()));
                        continue;
                    }
                    let statuses = refresh_hotkey_bindings(
                        &mut registered,
                        bindings,
                        &mut next_id,
                        MACRO_HOTKEY_START_ID,
                        |id| unsafe {
                            UnregisterHotKey(null_mut(), id);
                        },
                        |id, parsed| unsafe {
                            if RegisterHotKey(null_mut(), id, parsed.modifiers, parsed.vk) == 0 {
                                Err(std::io::Error::last_os_error().to_string())
                            } else {
                                Ok(())
                            }
                        },
                    );

                    *registration_statuses.write() = statuses.clone();
                    let _ = app.emit("trigger:status", statuses.clone());
                    let errors = statuses
                        .iter()
                        .filter_map(|status| {
                            status
                                .error
                                .as_ref()
                                .map(|error| format!("{} ({error})", status.combo))
                        })
                        .collect::<Vec<_>>();
                    let result = if errors.is_empty() {
                        Ok(())
                    } else {
                        Err(format!(
                            "some hotkeys could not be registered: {}",
                            errors.join(", ")
                        ))
                    };
                    let _ = reply_tx.send(result);
                }
            }
        }

        thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(windows)]
fn refresh_hotkey_bindings(
    registered: &mut HashMap<i32, HotkeyBinding>,
    bindings: Vec<HotkeyBinding>,
    next_id: &mut i32,
    first_id: i32,
    mut unregister: impl FnMut(i32),
    mut register: impl FnMut(i32, &ParsedHotkey) -> Result<(), String>,
) -> Vec<HotkeyRegistrationStatus> {
    for id in registered.keys().copied().collect::<Vec<_>>() {
        unregister(id);
    }
    registered.clear();

    let mut statuses = Vec::with_capacity(bindings.len());
    for binding in bindings {
        let registration = validate_hotkey_combo(&binding.combo)
            .and_then(|_| parse_hotkey(&binding.combo))
            .and_then(|parsed| {
                if *next_id < first_id {
                    *next_id = first_id;
                }
                let id = *next_id;
                *next_id = next_id.saturating_add(1);
                register(id, &parsed)?;
                registered.insert(id, binding.clone());
                Ok(())
            });
        statuses.push(HotkeyRegistrationStatus {
            macro_id: binding.macro_id,
            combo: binding.combo,
            registered: registration.is_ok(),
            error: registration.err(),
        });
    }
    statuses
}

#[cfg(windows)]
fn cancel_refresh_if_pending(state: &AtomicU8) -> bool {
    state
        .compare_exchange(
            REFRESH_PENDING,
            REFRESH_CANCELLED,
            Ordering::SeqCst,
            Ordering::SeqCst,
        )
        .is_ok()
}

#[cfg(windows)]
fn begin_refresh_if_pending(state: &AtomicU8) -> bool {
    state
        .compare_exchange(
            REFRESH_PENDING,
            REFRESH_PROCESSING,
            Ordering::SeqCst,
            Ordering::SeqCst,
        )
        .is_ok()
}

#[cfg(windows)]
fn process_hotkey_messages(
    app: &AppHandle,
    registered: &HashMap<i32, HotkeyBinding>,
    emergency_stop_registered: bool,
    emergency_stop: &EmergencyStopSignal,
    emergency_stop_id: i32,
) {
    use std::{mem::zeroed, ptr::null_mut};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE, WM_HOTKEY,
    };

    unsafe {
        let mut msg = zeroed::<MSG>();
        while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
            if msg.message == WM_HOTKEY {
                let id = msg.wParam as i32;
                if id == emergency_stop_id && emergency_stop_registered {
                    let _ = signal_emergency_stop(emergency_stop);
                } else if let Some(binding) = registered.get(&id) {
                    let _ = app.emit(
                        "trigger:fired",
                        TriggerFired {
                            macro_id: binding.macro_id.clone(),
                            source: format!("hotkey:{}", binding.combo),
                            generation: emergency_stop.signal_epoch.load(Ordering::SeqCst),
                        },
                    );
                }
            } else {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

#[cfg(windows)]
fn signal_emergency_stop(emergency_stop: &EmergencyStopSignal) -> Result<(), String> {
    let generation = emergency_stop.signal_epoch.fetch_add(1, Ordering::SeqCst) + 1;
    emergency_stop.playback.request_cancel();
    let _gate = emergency_stop.commit_gate.lock();
    emergency_stop
        .generation
        .store(generation, Ordering::SeqCst);
    emergency_stop
        .tx
        .send(generation)
        .map_err(|error| format!("failed to queue emergency stop: {error}"))
}

#[cfg(windows)]
struct ParsedHotkey {
    modifiers: u32,
    vk: u32,
}

#[cfg(windows)]
impl PartialEq for ParsedHotkey {
    fn eq(&self, other: &Self) -> bool {
        self.modifiers == other.modifiers && self.vk == other.vk
    }
}

#[cfg(windows)]
impl Eq for ParsedHotkey {}

#[cfg(windows)]
fn is_reserved_emergency_stop_hotkey(combo: &str) -> Result<bool, String> {
    Ok(parse_hotkey(combo)? == parse_hotkey(DEFAULT_EMERGENCY_STOP_HOTKEY)?)
}

#[cfg(windows)]
fn validate_hotkey_combo(combo: &str) -> Result<(), String> {
    if is_reserved_emergency_stop_hotkey(combo)? {
        return Err(format!(
            "{} is reserved for emergency stop",
            DEFAULT_EMERGENCY_STOP_HOTKEY
        ));
    }

    parse_hotkey(combo).map(|_| ())
}

#[cfg(not(windows))]
fn validate_hotkey_combo(combo: &str) -> Result<(), String> {
    if combo
        .trim()
        .eq_ignore_ascii_case(DEFAULT_EMERGENCY_STOP_HOTKEY)
    {
        Err(format!(
            "{} is reserved for emergency stop",
            DEFAULT_EMERGENCY_STOP_HOTKEY
        ))
    } else {
        Ok(())
    }
}

#[cfg(windows)]
fn parse_hotkey(combo: &str) -> Result<ParsedHotkey, String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

    let mut modifiers = MOD_NOREPEAT;
    let mut key = None;

    for part in combo
        .split('+')
        .map(|part| part.trim())
        .filter(|part| !part.is_empty())
    {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => modifiers |= MOD_CONTROL,
            "alt" | "option" => modifiers |= MOD_ALT,
            "shift" => modifiers |= MOD_SHIFT,
            "win" | "windows" | "meta" | "cmd" | "command" => modifiers |= MOD_WIN,
            other => {
                if key.replace(parse_vk(other)?).is_some() {
                    return Err("hotkey must contain only one non-modifier key".into());
                }
            }
        }
    }

    let Some(vk) = key else {
        return Err("hotkey must include a key".into());
    };

    Ok(ParsedHotkey { modifiers, vk })
}

#[cfg(windows)]
fn parse_vk(key: &str) -> Result<u32, String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

    if key.len() == 1 {
        let ch = key.chars().next().unwrap().to_ascii_uppercase();
        if ch.is_ascii_alphanumeric() {
            return Ok(ch as u32);
        }
    }

    if let Some(number) = key
        .strip_prefix('f')
        .and_then(|item| item.parse::<u32>().ok())
    {
        if (1..=24).contains(&number) {
            return Ok(VK_F1 as u32 + number - 1);
        }
    }

    match key {
        "escape" | "esc" => Ok(VK_ESCAPE as u32),
        "space" => Ok(VK_SPACE as u32),
        "enter" | "return" => Ok(VK_RETURN as u32),
        "tab" => Ok(VK_TAB as u32),
        "backspace" => Ok(VK_BACK as u32),
        "delete" | "del" => Ok(VK_DELETE as u32),
        "insert" | "ins" => Ok(VK_INSERT as u32),
        "home" => Ok(VK_HOME as u32),
        "end" => Ok(VK_END as u32),
        "pageup" | "pgup" => Ok(VK_PRIOR as u32),
        "pagedown" | "pgdn" => Ok(VK_NEXT as u32),
        "left" => Ok(VK_LEFT as u32),
        "right" => Ok(VK_RIGHT as u32),
        "up" => Ok(VK_UP as u32),
        "down" => Ok(VK_DOWN as u32),
        _ => Err(format!("unsupported hotkey key '{key}'")),
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn parses_common_hotkey() {
        let parsed = parse_hotkey("Ctrl+Alt+P").unwrap();
        assert_eq!(parsed.vk, 'P' as u32);
        assert_ne!(parsed.modifiers, 0);
    }

    #[test]
    fn rejects_multiple_keys() {
        assert!(parse_hotkey("Ctrl+A+B").is_err());
    }

    #[test]
    fn rejects_empty_and_unsupported_trigger_bindings() {
        assert!(validate_trigger(&TriggerSpec::Hotkey { combo: " ".into() }).is_err());
        assert!(validate_trigger(&TriggerSpec::GamepadButton {
            device: None,
            button: "LaunchMissiles".into(),
        })
        .is_err());
        assert!(validate_trigger(&TriggerSpec::GamepadButton {
            device: Some(" ".into()),
            button: "South".into(),
        })
        .is_err());
    }

    #[test]
    fn accepts_supported_gamepad_binding() {
        assert!(validate_trigger(&TriggerSpec::GamepadButton {
            device: Some("GamepadId(0)".into()),
            button: "South".into(),
        })
        .is_ok());
    }

    #[test]
    fn failed_hotkey_does_not_disable_other_valid_bindings() {
        let mut registered = HashMap::new();
        let mut next_id = 1000;
        let statuses = refresh_hotkey_bindings(
            &mut registered,
            vec![
                HotkeyBinding {
                    macro_id: "macro-a".into(),
                    combo: "Ctrl+Alt+A".into(),
                },
                HotkeyBinding {
                    macro_id: "macro-b".into(),
                    combo: "Ctrl+Alt+B".into(),
                },
            ],
            &mut next_id,
            1000,
            |_| {},
            |_id, parsed| {
                if parsed.vk == 'B' as u32 {
                    Err("already registered".into())
                } else {
                    Ok(())
                }
            },
        );

        assert_eq!(registered.len(), 1);
        assert_eq!(statuses.len(), 2);
        assert!(statuses[0].registered);
        assert!(!statuses[1].registered);
        assert_eq!(statuses[1].error.as_deref(), Some("already registered"));
    }

    #[test]
    fn parses_emergency_stop_hotkey() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MOD_ALT, MOD_CONTROL, VK_ESCAPE};

        let parsed = parse_hotkey(DEFAULT_EMERGENCY_STOP_HOTKEY).unwrap();

        assert_eq!(parsed.vk, VK_ESCAPE as u32);
        assert_ne!(parsed.modifiers & MOD_CONTROL, 0);
        assert_ne!(parsed.modifiers & MOD_ALT, 0);
    }

    #[test]
    fn reserves_emergency_stop_hotkey_for_system_use() {
        assert!(is_reserved_emergency_stop_hotkey("Ctrl+Alt+Esc").unwrap());
        assert!(!is_reserved_emergency_stop_hotkey("Ctrl+Alt+P").unwrap());
    }

    #[test]
    fn rejects_reserved_hotkey_trigger_before_persistence() {
        let trigger = TriggerSpec::Hotkey {
            combo: "Ctrl+Alt+Esc".into(),
        };

        let error = validate_trigger(&trigger).unwrap_err();

        assert!(error.contains("reserved for emergency stop"));
    }

    #[test]
    fn caps_hotkey_refresh_work_to_preserve_emergency_stop_latency() {
        validate_hotkey_binding_count(MAX_HOTKEY_BINDINGS).unwrap();
        let error = validate_hotkey_binding_count(MAX_HOTKEY_BINDINGS + 1).unwrap_err();
        assert!(error.contains("too many global hotkey triggers"));
    }

    #[test]
    fn rejects_native_input_when_emergency_stop_is_unavailable() {
        let status = EmergencyStopHotkeyStatus {
            hotkey: DEFAULT_EMERGENCY_STOP_HOTKEY.into(),
            generation: 0,
            registered: false,
            error: Some("already in use".into()),
        };

        let error = ensure_emergency_stop_available(&status).unwrap_err();

        assert!(error.contains("native input is disabled"));
        assert!(error.contains(DEFAULT_EMERGENCY_STOP_HOTKEY));
        assert!(error.contains("already in use"));
    }

    #[test]
    fn allows_native_input_when_emergency_stop_is_registered() {
        let status = EmergencyStopHotkeyStatus {
            hotkey: DEFAULT_EMERGENCY_STOP_HOTKEY.into(),
            generation: 0,
            registered: true,
            error: None,
        };

        ensure_emergency_stop_available(&status).unwrap();
    }

    #[test]
    fn emergency_epoch_advances_before_stop_is_queued() {
        let epoch = AtomicU64::new(7);
        let generation = AtomicU64::new(7);
        let commit_gate = Mutex::new(());
        let playback = PlaybackRuntime::new();
        let (tx, rx) = mpsc::channel();
        let emergency_stop = EmergencyStopSignal {
            tx,
            signal_epoch: Arc::new(epoch),
            generation: Arc::new(generation),
            commit_gate: Arc::new(commit_gate),
            playback,
        };

        signal_emergency_stop(&emergency_stop).unwrap();

        assert_eq!(emergency_stop.signal_epoch.load(Ordering::SeqCst), 8);
        assert_eq!(emergency_stop.generation.load(Ordering::SeqCst), 8);
        assert_eq!(rx.try_recv().expect("emergency stop should be queued"), 8);
    }

    #[test]
    fn emergency_signal_is_immediate_but_queueing_waits_for_atomic_commit_gate() {
        let commit_gate = Arc::new(Mutex::new(()));
        let held_commit = commit_gate.lock();
        let (tx, rx) = mpsc::channel();
        let emergency_stop = EmergencyStopSignal {
            tx,
            signal_epoch: Arc::new(AtomicU64::new(2)),
            generation: Arc::new(AtomicU64::new(2)),
            commit_gate: commit_gate.clone(),
            playback: PlaybackRuntime::new(),
        };
        let request = emergency_stop.clone();
        let signal = thread::spawn(move || signal_emergency_stop(&request));

        let deadline = Instant::now() + Duration::from_secs(1);
        while emergency_stop.signal_epoch.load(Ordering::SeqCst) != 3 && Instant::now() < deadline {
            thread::yield_now();
        }
        assert_eq!(emergency_stop.signal_epoch.load(Ordering::SeqCst), 3);
        assert_eq!(emergency_stop.generation.load(Ordering::SeqCst), 2);
        assert!(rx.try_recv().is_err());

        drop(held_commit);
        signal.join().unwrap().unwrap();
        assert_eq!(emergency_stop.generation.load(Ordering::SeqCst), 3);
        assert_eq!(rx.try_recv().unwrap(), 3);
    }

    #[test]
    fn timed_out_refresh_cannot_begin_after_cancellation() {
        let state = AtomicU8::new(REFRESH_PENDING);

        assert!(cancel_refresh_if_pending(&state));
        assert!(!begin_refresh_if_pending(&state));
        assert_eq!(state.load(Ordering::SeqCst), REFRESH_CANCELLED);
    }

    #[test]
    fn processing_refresh_cannot_be_reported_as_cancelled() {
        let state = AtomicU8::new(REFRESH_PENDING);

        assert!(begin_refresh_if_pending(&state));
        assert!(!cancel_refresh_if_pending(&state));
        assert_eq!(state.load(Ordering::SeqCst), REFRESH_PROCESSING);
    }
}
