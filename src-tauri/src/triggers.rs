use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant},
};

#[cfg(windows)]
use std::collections::HashMap;
#[cfg(windows)]
use std::sync::atomic::AtomicU8;

use gilrs::{EventType, Gilrs};
#[cfg(any(windows, target_os = "macos"))]
use parking_lot::Mutex;
use parking_lot::RwLock;
use tauri::{AppHandle, Emitter};
#[cfg(target_os = "macos")]
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut as PluginShortcut, ShortcutState};

use crate::model::{
    EmergencyStopHotkeyStatus, GamepadAvailability, GamepadInfo, GamepadRegistrationStatus,
    GamepadStatus, HotkeyRegistrationStatus, MacroProfile, PlaybackState, TriggerFired,
    TriggerHealthStatus, TriggerMode, TriggerSpec,
};
use crate::platform::{hotkey_health, refresh_hotkeys, shutdown_hotkeys, HotkeyBackend};
use crate::playback::PlaybackRuntime;
use crate::schedules::{validate_schedule, ScheduleRuntime};
#[cfg(target_os = "macos")]
use crate::shortcut::emergency_stop_display;
#[cfg(windows)]
use crate::shortcut::ShortcutModifier;
#[cfg(any(windows, target_os = "macos"))]
use crate::shortcut::ShortcutPlatform;
use crate::shortcut::{
    current_platform as current_shortcut_platform, parse_shortcut, validate_registration,
    EMERGENCY_STOP_STORAGE,
};
#[cfg(windows)]
use crate::trigger_runs::{HeldHotkeys, HotkeyKeys};
use crate::trigger_runs::{RunClaim, TriggerRuns};

pub const DEFAULT_EMERGENCY_STOP_HOTKEY: &str = EMERGENCY_STOP_STORAGE;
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

#[derive(Debug, Clone)]
struct TriggerDispatchState {
    revision: u64,
    registrations_ready: bool,
    dispatch_enabled: bool,
    error: Option<String>,
}

impl TriggerDispatchState {
    fn new() -> Self {
        Self {
            revision: 0,
            registrations_ready: false,
            dispatch_enabled: false,
            error: Some("macro triggers have not been initialized".into()),
        }
    }

    fn advance(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    fn begin_refresh(&mut self) {
        self.advance();
        self.registrations_ready = false;
        self.dispatch_enabled = false;
    }

    fn complete_refresh(&mut self, activate: bool) {
        self.advance();
        self.registrations_ready = true;
        self.dispatch_enabled = activate;
        self.error = None;
    }

    #[cfg(target_os = "macos")]
    fn next_completion_revision(&self) -> u64 {
        self.revision.saturating_add(1)
    }

    fn fail(&mut self, error: String) {
        self.advance();
        self.registrations_ready = false;
        self.dispatch_enabled = false;
        self.error = Some(error);
    }

    fn activate(&mut self) -> Result<(), String> {
        if !self.registrations_ready {
            return Err("macro trigger registrations are not ready".into());
        }
        if let Some(error) = &self.error {
            return Err(format!("macro triggers are disabled: {error}"));
        }
        // Activation opens dispatch for the registrations completed by the
        // preceding refresh. It must not create a new registration identity:
        // macOS callbacks capture that identity while preflight is suspended.
        self.dispatch_enabled = true;
        Ok(())
    }

    fn event_revision(&self) -> Option<u64> {
        self.dispatch_enabled.then_some(self.revision)
    }

    fn validate_event(&self, expected_revision: u64) -> Result<(), String> {
        if let Some(error) = &self.error {
            return Err(format!("macro trigger is disabled: {error}"));
        }
        if !self.dispatch_enabled {
            return Err(
                "macro trigger was cancelled because trigger dispatch is not active".into(),
            );
        }
        if self.revision != expected_revision {
            return Err("macro trigger was cancelled because trigger configuration changed".into());
        }
        Ok(())
    }

    fn status(&self) -> TriggerHealthStatus {
        TriggerHealthStatus {
            revision: self.revision,
            dispatch_enabled: self.dispatch_enabled,
            error: self.error.clone(),
        }
    }
}

#[derive(Clone)]
struct TriggerDispatch {
    app: AppHandle,
    state: Arc<RwLock<TriggerDispatchState>>,
    playback: PlaybackRuntime,
    runs: TriggerRuns,
}

impl TriggerDispatch {
    fn new(app: AppHandle, playback: PlaybackRuntime) -> Self {
        Self {
            app,
            state: Arc::new(RwLock::new(TriggerDispatchState::new())),
            playback,
            runs: TriggerRuns::default(),
        }
    }

    /// Handles a hotkey or button press. A hold returns the flag to set when
    /// the key is released.
    fn press(
        &self,
        macro_id: &str,
        source: String,
        mode: Option<TriggerMode>,
        (generation, trigger_revision): (u64, u64),
    ) -> Option<Arc<AtomicBool>> {
        let now = Instant::now();
        let (trigger_run, ended) = match mode {
            None => (None, None),
            Some(TriggerMode::Toggle) => {
                let run = self.runs.press_toggle(macro_id, now, || {
                    self.playback.on_trigger_press(&self.app, macro_id, true)
                })?;
                (Some(run), None)
            }
            Some(TriggerMode::Hold) => {
                let (run, ended) = self.runs.press_hold(macro_id, now, || {
                    self.playback.on_trigger_press(&self.app, macro_id, false)
                })?;
                // A refresh that began before this hold existed did not end it.
                if self.event_revision() != Some(trigger_revision) {
                    ended.store(true, Ordering::SeqCst);
                    return None;
                }
                (Some(run), Some(ended))
            }
        };
        self.emit_fired(macro_id, source, generation, trigger_revision, trigger_run);
        ended
    }

    /// Asks for a scheduled run, or returns why it is skipped.
    fn start_scheduled(
        &self,
        macro_id: &str,
        expected_epoch: u64,
        emergency_stop_pending: &AtomicBool,
        emergency_epoch: &AtomicU64,
    ) -> Result<(), String> {
        let Some((generation, trigger_revision)) =
            trigger_event_snapshot(emergency_stop_pending, emergency_epoch, self)
                .filter(|(generation, _)| *generation == expected_epoch)
        else {
            return Err(self.state.read().error.clone().unwrap_or_else(|| {
                "a recording, an emergency stop or a trigger change was in progress".into()
            }));
        };
        let busy = || "another macro was running or starting".to_string();
        if self.playback.status().state != PlaybackState::Idle {
            return Err(busy());
        }
        let run = self
            .runs
            .request_scheduled(macro_id, Instant::now())
            .ok_or_else(busy)?;
        self.emit_fired(
            macro_id,
            "schedule".into(),
            generation,
            trigger_revision,
            Some(run),
        );
        Ok(())
    }

    fn emit_fired(
        &self,
        macro_id: &str,
        source: String,
        generation: u64,
        trigger_revision: u64,
        trigger_run: Option<u64>,
    ) {
        let _ = self.app.emit(
            "trigger:fired",
            TriggerFired {
                macro_id: macro_id.to_string(),
                source,
                generation,
                trigger_revision,
                trigger_run,
            },
        );
    }

    fn begin_refresh(&self) {
        self.state.write().begin_refresh();
        self.runs.end_holds();
        self.emit_status();
    }

    fn complete_refresh(&self, activate: bool) {
        self.state.write().complete_refresh(activate);
        self.emit_status();
    }

    fn fail(&self, error: String) {
        self.state.write().fail(error);
        self.runs.end_holds();
        self.emit_status();
    }

    fn activate(&self) -> Result<(), String> {
        self.state.write().activate()?;
        self.emit_status();
        Ok(())
    }

    fn event_revision(&self) -> Option<u64> {
        self.state.read().event_revision()
    }

    #[cfg(target_os = "macos")]
    fn next_completion_revision(&self) -> u64 {
        self.state.read().next_completion_revision()
    }

    fn validate_event(&self, expected_revision: u64) -> Result<(), String> {
        self.state.read().validate_event(expected_revision)
    }

    fn status(&self) -> TriggerHealthStatus {
        self.state.read().status()
    }

    fn emit_status(&self) {
        let _ = self.app.emit("trigger:health", self.status());
    }
}

#[derive(Clone)]
pub struct TriggerRuntime {
    hotkeys: HotkeyRuntime,
    gamepads: GamepadRuntime,
    schedules: ScheduleRuntime,
    dispatch: TriggerDispatch,
}

#[derive(Clone, Default)]
pub(crate) struct TriggerRecoveryBaseline {
    unavailable_hotkeys: HashSet<(String, String)>,
}

impl TriggerRuntime {
    pub fn new(
        app: AppHandle,
        safety_stop: SafetyStopSignal,
        emergency_generation: Arc<AtomicU64>,
        playback: PlaybackRuntime,
        schedule_pause_marker: PathBuf,
    ) -> Self {
        let gamepad_emergency_epoch = safety_stop.signal_epoch.clone();
        let gamepad_emergency_pending = safety_stop.pending.clone();
        let dispatch = TriggerDispatch::new(app.clone(), playback);
        let schedules = ScheduleRuntime::new(
            app.clone(),
            safety_stop.signal_epoch.clone(),
            schedule_pause_marker,
            {
                let dispatch = dispatch.clone();
                let pending = safety_stop.pending.clone();
                let epoch = safety_stop.signal_epoch.clone();
                move |macro_id, expected_epoch| {
                    dispatch.start_scheduled(macro_id, expected_epoch, &pending, &epoch)
                }
            },
        );
        Self {
            schedules,
            hotkeys: HotkeyRuntime::new(
                app.clone(),
                safety_stop,
                emergency_generation,
                dispatch.clone(),
            ),
            gamepads: GamepadRuntime::new(
                app,
                gamepad_emergency_epoch,
                gamepad_emergency_pending,
                dispatch.clone(),
            ),
            dispatch,
        }
    }

    pub fn refresh(&self, macros: &[MacroProfile]) -> Result<(), String> {
        self.refresh_internal(macros, true, false, None)
    }

    pub fn restore(&self, macros: &[MacroProfile]) -> Result<(), String> {
        self.refresh_internal(macros, true, false, None)
    }

    pub fn recovery_baseline(&self) -> TriggerRecoveryBaseline {
        TriggerRecoveryBaseline {
            unavailable_hotkeys: unavailable_hotkey_bindings(&self.hotkeys.registration_statuses()),
        }
    }

    pub fn restore_from_baseline(
        &self,
        macros: &[MacroProfile],
        baseline: &TriggerRecoveryBaseline,
    ) -> Result<(), String> {
        self.refresh_internal(macros, true, true, Some(baseline))
    }

    pub fn preflight(&self, macros: &[MacroProfile]) -> Result<(), String> {
        self.refresh_internal(macros, false, true, None)
    }

    fn refresh_internal(
        &self,
        macros: &[MacroProfile],
        activate: bool,
        require_all_registered: bool,
        recovery_baseline: Option<&TriggerRecoveryBaseline>,
    ) -> Result<(), String> {
        let mut hotkeys = Vec::new();

        for macro_profile in macros {
            match &macro_profile.trigger {
                TriggerSpec::Hotkey { combo, mode } if !combo.trim().is_empty() => {
                    hotkeys.push(HotkeyBinding {
                        macro_id: macro_profile.id.clone(),
                        combo: combo.clone(),
                        mode: *mode,
                    });
                }
                _ => {}
            }
        }

        let unavailable_before = recovery_baseline
            .map(|baseline| baseline.unavailable_hotkeys.clone())
            .unwrap_or_else(|| unavailable_hotkey_bindings(&self.hotkeys.registration_statuses()));
        self.dispatch.begin_refresh();
        if let Err(error) = validate_hotkey_binding_count(hotkeys.len()) {
            self.dispatch
                .fail(format!("macro trigger registration failed: {error}"));
            return Err(error);
        }
        let hotkey_result = refresh_hotkeys(&self.hotkeys, hotkeys);
        self.gamepads.refresh(macros);
        self.schedules.refresh(macros);
        match hotkey_result {
            Ok(outcome) => {
                let registration_statuses = self.hotkeys.registration_statuses();
                let newly_unavailable =
                    newly_unavailable_hotkeys(&unavailable_before, &registration_statuses);
                let blocking_errors = if !newly_unavailable.is_empty() {
                    newly_unavailable
                } else if !outcome.registration_errors.is_empty()
                    && registration_statuses.iter().all(|status| status.registered)
                {
                    outcome.registration_errors
                } else {
                    Vec::new()
                };
                if require_all_registered && !blocking_errors.is_empty() {
                    let error = format!(
                        "some new or changed hotkeys could not be registered: {}",
                        blocking_errors.join(", ")
                    );
                    self.dispatch
                        .fail(format!("macro trigger registration failed: {error}"));
                    return Err(error);
                }
                self.dispatch.complete_refresh(activate);
                Ok(())
            }
            Err(error) => {
                self.dispatch
                    .fail(format!("macro trigger registration failed: {error}"));
                Err(error)
            }
        }
    }

    pub fn gamepad_status(&self) -> GamepadStatus {
        self.gamepads.status()
    }

    pub fn emergency_stop_hotkey_status(&self) -> EmergencyStopHotkeyStatus {
        hotkey_health(&self.hotkeys).emergency
    }

    pub fn hotkey_registration_statuses(&self) -> Vec<HotkeyRegistrationStatus> {
        hotkey_health(&self.hotkeys).registrations
    }

    pub fn health_status(&self) -> TriggerHealthStatus {
        self.dispatch.status()
    }

    pub fn activate_preflighted(&self) -> Result<(), String> {
        self.dispatch.activate()
    }

    pub fn ensure_trigger_event_current(&self, revision: u64) -> Result<(), String> {
        self.dispatch.validate_event(revision)
    }

    pub(crate) fn claim_run(&self, run: u64, macro_id: &str) -> RunClaim {
        self.dispatch.runs.claim(run, macro_id, Instant::now())
    }

    pub(crate) fn schedules(&self) -> &ScheduleRuntime {
        &self.schedules
    }

    pub fn mark_restoration_failure(&self, error: String) {
        self.dispatch.fail(error);
    }

    pub fn ensure_emergency_stop_available(&self) -> Result<(), String> {
        ensure_emergency_stop_available(&self.emergency_stop_hotkey_status())
    }

    pub fn shutdown(&self) -> Result<(), String> {
        shutdown_hotkeys(&self.hotkeys)
    }

    pub fn validate_profile(&self, macro_profile: &MacroProfile) -> Result<(), String> {
        validate_trigger(&macro_profile.trigger)
    }
}

fn hotkey_status_identity(status: &HotkeyRegistrationStatus) -> (String, String) {
    let combo = current_shortcut_platform()
        .and_then(|platform| parse_shortcut(&status.combo, platform).ok())
        .map(|shortcut| shortcut.storage_combo())
        .unwrap_or_else(|| status.combo.trim().to_ascii_lowercase());
    (status.macro_id.clone(), combo)
}

fn unavailable_hotkey_bindings(statuses: &[HotkeyRegistrationStatus]) -> HashSet<(String, String)> {
    statuses
        .iter()
        .filter(|status| !status.registered)
        .map(hotkey_status_identity)
        .collect()
}

fn newly_unavailable_hotkeys(
    unavailable_before: &HashSet<(String, String)>,
    statuses: &[HotkeyRegistrationStatus],
) -> Vec<String> {
    statuses
        .iter()
        .filter(|status| {
            !status.registered && !unavailable_before.contains(&hotkey_status_identity(status))
        })
        .map(|status| {
            format!(
                "{} ({})",
                status.combo,
                status.error.as_deref().unwrap_or("registration failed")
            )
        })
        .collect()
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
        TriggerSpec::Schedule { schedule } => {
            if !cfg!(windows) {
                return Err("scheduled macros are only supported on Windows".into());
            }
            validate_schedule(schedule)
        }
        TriggerSpec::Hotkey { combo, .. } => {
            if combo.trim().is_empty() {
                Err("hotkey trigger must include a key combination".into())
            } else {
                validate_hotkey_combo(combo)
            }
        }
        TriggerSpec::GamepadButton { device, button, .. } => {
            if device.as_ref().is_some_and(|value| value.trim().is_empty()) {
                return Err("gamepad device must be non-empty or null".into());
            }
            if button.trim().is_empty() {
                return Err("gamepad trigger must include a button".into());
            }
            if canonical_gamepad_button(button).is_none() {
                return Err(format!("unsupported gamepad button '{button}'"));
            }
            Ok(())
        }
    }
}

fn canonical_gamepad_button(button: &str) -> Option<&'static str> {
    SUPPORTED_GAMEPAD_BUTTONS
        .iter()
        .copied()
        .find(|supported| supported.eq_ignore_ascii_case(button.trim()))
}

#[derive(Clone)]
struct HotkeyBinding {
    macro_id: String,
    combo: String,
    mode: Option<TriggerMode>,
}

#[derive(Clone)]
struct GamepadBinding {
    macro_id: String,
    device: Option<String>,
    button: String,
    mode: Option<TriggerMode>,
    validation_error: Option<String>,
}

struct GamepadRuntimeState {
    revision: u64,
    availability: GamepadAvailability,
    error: Option<String>,
    devices: Vec<GamepadInfo>,
    bindings: Vec<GamepadBinding>,
}

#[derive(Clone)]
struct GamepadRuntime {
    app: AppHandle,
    state: Arc<RwLock<GamepadRuntimeState>>,
}

impl GamepadRuntime {
    fn new(
        app: AppHandle,
        emergency_epoch: Arc<AtomicU64>,
        emergency_stop_pending: Arc<AtomicBool>,
        dispatch: TriggerDispatch,
    ) -> Self {
        let runtime = Self {
            app: app.clone(),
            state: Arc::new(RwLock::new(GamepadRuntimeState {
                revision: 0,
                availability: GamepadAvailability::Initializing,
                error: None,
                devices: Vec::new(),
                bindings: Vec::new(),
            })),
        };

        spawn_gamepad_thread(
            app,
            runtime.state.clone(),
            emergency_epoch,
            emergency_stop_pending,
            dispatch,
        );
        runtime
    }

    fn refresh(&self, macros: &[MacroProfile]) {
        let mut state = self.state.write();
        state.bindings = gamepad_bindings(macros);
        state.revision = state.revision.saturating_add(1);
        drop(state);
        emit_gamepad_status(&self.app, &self.state);
    }

    fn status(&self) -> GamepadStatus {
        gamepad_status_snapshot(&self.state.read())
    }
}

fn spawn_gamepad_thread(
    app: AppHandle,
    state: Arc<RwLock<GamepadRuntimeState>>,
    emergency_epoch: Arc<AtomicU64>,
    emergency_stop_pending: Arc<AtomicBool>,
    dispatch: TriggerDispatch,
) {
    thread::spawn(move || {
        let mut gilrs = match Gilrs::new() {
            Ok(gilrs) => {
                let mut current = state.write();
                current.availability = GamepadAvailability::Available;
                current.error = None;
                current.revision = current.revision.saturating_add(1);
                drop(current);
                emit_gamepad_status(&app, &state);
                gilrs
            }
            Err(error) => {
                let mut current = state.write();
                current.availability = GamepadAvailability::Unavailable;
                current.error = Some(format!("gamepad support unavailable: {error}"));
                current.revision = current.revision.saturating_add(1);
                drop(current);
                emit_gamepad_status(&app, &state);
                return;
            }
        };
        let mut last_device_refresh = Instant::now() - Duration::from_secs(10);
        let mut held_buttons = Vec::new();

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
                let mut current = state.write();
                let changed = current.devices != next_devices;
                current.devices = next_devices;
                if changed {
                    current.revision = current.revision.saturating_add(1);
                }
                drop(current);
                if changed {
                    emit_gamepad_status(&app, &state);
                }
                last_device_refresh = Instant::now();
            }

            while let Some(event) = gilrs.next_event() {
                match event.event {
                    EventType::ButtonReleased(_, code) => {
                        end_held_buttons(&mut held_buttons, |held| *held != (event.id, code));
                    }
                    EventType::Disconnected => {
                        end_held_buttons(&mut held_buttons, |(id, _)| *id != event.id);
                    }
                    _ => {}
                }
                if let EventType::ButtonPressed(button, code) = event.event {
                    let Some((trigger_generation, trigger_revision)) = trigger_event_snapshot(
                        &emergency_stop_pending,
                        &emergency_epoch,
                        &dispatch,
                    ) else {
                        continue;
                    };
                    let button_name = format!("{button:?}");
                    let bindings = state.read().bindings.clone();

                    for binding in bindings {
                        if binding.validation_error.is_some() {
                            continue;
                        }
                        if binding.button.eq_ignore_ascii_case(&button_name) {
                            if let Some(ended) = dispatch.press(
                                &binding.macro_id,
                                format!("gamepad:{button_name}"),
                                binding.mode,
                                (trigger_generation, trigger_revision),
                            ) {
                                held_buttons.push(((event.id, code), ended));
                            }
                        }
                    }
                }
            }
            // The release event can be lost together with the device.
            end_held_buttons(&mut held_buttons, |(id, code)| {
                gilrs
                    .connected_gamepad(*id)
                    .is_some_and(|gamepad| gamepad.state().is_pressed(*code))
            });

            thread::sleep(Duration::from_millis(16));
        }
    });
}

fn end_held_buttons<T>(held: &mut Vec<(T, Arc<AtomicBool>)>, is_still_held: impl Fn(&T) -> bool) {
    held.retain(|(button, ended)| {
        if !is_still_held(button) {
            ended.store(true, Ordering::SeqCst);
        }
        !ended.load(Ordering::SeqCst)
    });
}

fn emit_gamepad_status(app: &AppHandle, state: &RwLock<GamepadRuntimeState>) {
    let _ = app.emit("gamepad:status", gamepad_status_snapshot(&state.read()));
}

fn gamepad_bindings(macros: &[MacroProfile]) -> Vec<GamepadBinding> {
    macros
        .iter()
        .filter_map(|macro_profile| {
            let TriggerSpec::GamepadButton {
                device,
                button,
                mode,
            } = &macro_profile.trigger
            else {
                return None;
            };
            Some(GamepadBinding {
                macro_id: macro_profile.id.clone(),
                device: device.clone(),
                button: canonical_gamepad_button(button)
                    .unwrap_or_else(|| button.trim())
                    .to_string(),
                mode: *mode,
                validation_error: device.as_ref().map(|_| {
                    "device-specific gamepad triggers are not supported in V1; use any connected gamepad"
                        .to_string()
                }).or_else(|| validate_trigger(&macro_profile.trigger).err()),
            })
        })
        .collect()
}

fn gamepad_status_snapshot(state: &GamepadRuntimeState) -> GamepadStatus {
    let registrations = state
        .bindings
        .iter()
        .map(|binding| {
            let (registered, error) = if let Some(error) = &binding.validation_error {
                (false, Some(error.clone()))
            } else {
                match state.availability {
                    GamepadAvailability::Initializing => {
                        (false, Some("gamepad support is initializing".into()))
                    }
                    GamepadAvailability::Available => (true, None),
                    GamepadAvailability::Unavailable => (false, state.error.clone()),
                }
            };
            GamepadRegistrationStatus {
                macro_id: binding.macro_id.clone(),
                device: binding.device.clone(),
                button: binding.button.clone(),
                registered,
                error,
            }
        })
        .collect();

    GamepadStatus {
        revision: state.revision,
        availability: state.availability,
        error: state.error.clone(),
        restart_required: state.availability == GamepadAvailability::Unavailable,
        devices: state.devices.clone(),
        registrations,
    }
}

#[cfg(windows)]
#[derive(Clone)]
struct HotkeyRuntime {
    tx: mpsc::Sender<HotkeyCommand>,
    emergency_stop_status: Arc<RwLock<EmergencyStopHotkeyStatus>>,
    registration_statuses: Arc<RwLock<Vec<HotkeyRegistrationStatus>>>,
    emergency_generation: Arc<AtomicU64>,
    join: Arc<Mutex<Option<thread::JoinHandle<()>>>>,
}

#[derive(Clone)]
struct HotkeyBackendHealth {
    emergency: EmergencyStopHotkeyStatus,
    registrations: Vec<HotkeyRegistrationStatus>,
}

#[derive(Debug, Default)]
struct HotkeyRefreshOutcome {
    registration_errors: Vec<String>,
}

#[cfg(windows)]
enum HotkeyCommand {
    Refresh {
        bindings: Vec<HotkeyBinding>,
        reply_tx: mpsc::Sender<Result<HotkeyRefreshOutcome, String>>,
        state: Arc<AtomicU8>,
    },
    Shutdown {
        reply_tx: mpsc::Sender<()>,
    },
}

#[cfg(windows)]
const REFRESH_PENDING: u8 = 0;
#[cfg(windows)]
const REFRESH_PROCESSING: u8 = 1;
#[cfg(windows)]
const REFRESH_CANCELLED: u8 = 2;

pub(crate) enum SafetyStopCause {
    #[cfg_attr(not(windows), allow(dead_code))]
    EmergencyHotkey,
    PlatformTransition(String),
    PermissionLoss(String),
    RecordingDiscontinuity(String),
}

pub(crate) struct SafetyStopRequest {
    pub(crate) generation: u64,
    pub(crate) cause: SafetyStopCause,
}

#[derive(Clone)]
pub(crate) struct SafetyStopSignal {
    tx: mpsc::Sender<SafetyStopRequest>,
    signal_epoch: Arc<AtomicU64>,
    pending: Arc<AtomicBool>,
}

impl SafetyStopSignal {
    pub(crate) fn new(
        tx: mpsc::Sender<SafetyStopRequest>,
        signal_epoch: Arc<AtomicU64>,
        pending: Arc<AtomicBool>,
    ) -> Self {
        Self {
            tx,
            signal_epoch,
            pending,
        }
    }

    pub(crate) fn signal_platform_transition(&self, reason: String) -> Result<(), String> {
        self.signal(SafetyStopCause::PlatformTransition(reason))
    }

    pub(crate) fn signal_permission_loss(&self, reason: String) -> Result<(), String> {
        self.signal(SafetyStopCause::PermissionLoss(reason))
    }

    pub(crate) fn signal_recording_discontinuity(&self, reason: String) -> Result<(), String> {
        self.signal(SafetyStopCause::RecordingDiscontinuity(reason))
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub(crate) fn signal_emergency(&self) -> Result<(), String> {
        self.signal(SafetyStopCause::EmergencyHotkey)
    }

    fn signal(&self, cause: SafetyStopCause) -> Result<(), String> {
        if self.pending.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        let generation = self.signal_epoch.fetch_add(1, Ordering::SeqCst) + 1;
        if let Err(error) = self.tx.send(SafetyStopRequest { generation, cause }) {
            self.pending.store(false, Ordering::SeqCst);
            return Err(format!("failed to queue native safety stop: {error}"));
        }
        Ok(())
    }
}

#[cfg(windows)]
impl HotkeyRuntime {
    fn new(
        app: AppHandle,
        emergency_stop: SafetyStopSignal,
        emergency_generation: Arc<AtomicU64>,
        trigger_dispatch: TriggerDispatch,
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
        let join = thread::spawn({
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
                    trigger_dispatch,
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
            join: Arc::new(Mutex::new(Some(join))),
        }
    }

    fn refresh(&self, bindings: Vec<HotkeyBinding>) -> Result<HotkeyRefreshOutcome, String> {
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

    fn shutdown_with_timeout(&self, timeout: Duration) -> Result<(), String> {
        let mut join = self.join.lock();
        let Some(handle) = join.as_ref() else {
            return Ok(());
        };
        if handle.is_finished() {
            return join
                .take()
                .expect("hotkey worker handle checked above")
                .join()
                .map_err(|_| "hotkey worker panicked during shutdown".to_string());
        }
        let (reply_tx, reply_rx) = mpsc::channel();
        if let Err(error) = self.tx.send(HotkeyCommand::Shutdown { reply_tx }) {
            return Err(format!("failed to stop hotkey worker: {error}"));
        }
        if let Err(error) = reply_rx.recv_timeout(timeout) {
            return Err(format!("timed out while stopping hotkey worker: {error}"));
        }
        join.take()
            .expect("hotkey worker acknowledged shutdown")
            .join()
            .map_err(|_| "hotkey worker panicked during shutdown".to_string())
    }
}

#[cfg(windows)]
impl HotkeyBackend for HotkeyRuntime {
    type Binding = HotkeyBinding;
    type RefreshOutcome = HotkeyRefreshOutcome;
    type Health = HotkeyBackendHealth;

    fn refresh(&self, bindings: Vec<HotkeyBinding>) -> Result<HotkeyRefreshOutcome, String> {
        HotkeyRuntime::refresh(self, bindings)
    }

    fn health(&self) -> HotkeyBackendHealth {
        HotkeyBackendHealth {
            emergency: self.emergency_stop_hotkey_status(),
            registrations: self.registration_statuses(),
        }
    }

    fn shutdown(&self) -> Result<(), String> {
        self.shutdown_with_timeout(Duration::from_secs(2))
    }
}

#[cfg(target_os = "macos")]
#[derive(Clone)]
struct MacosHotkeyRuntime {
    app: AppHandle,
    emergency_stop_status: Arc<RwLock<EmergencyStopHotkeyStatus>>,
    registration_statuses: Arc<RwLock<Vec<HotkeyRegistrationStatus>>>,
    emergency_generation: Arc<AtomicU64>,
    emergency_registered: Arc<AtomicBool>,
    emergency_pending: Arc<AtomicBool>,
    emergency_signal_epoch: Arc<AtomicU64>,
    trigger_dispatch: TriggerDispatch,
    ordinary: Arc<Mutex<Vec<MacosRegisteredHotkey>>>,
    shutdown_started: Arc<AtomicBool>,
}

#[cfg(target_os = "macos")]
#[derive(Clone)]
struct MacosRegisteredHotkey {
    shortcut: PluginShortcut,
    binding: HotkeyBinding,
}

#[cfg(target_os = "macos")]
type HotkeyRuntime = MacosHotkeyRuntime;

#[cfg(not(any(windows, target_os = "macos")))]
#[derive(Clone)]
struct UnsupportedHotkeyRuntime {
    registration_statuses: Arc<RwLock<Vec<HotkeyRegistrationStatus>>>,
    emergency_generation: Arc<AtomicU64>,
}

#[cfg(not(any(windows, target_os = "macos")))]
type HotkeyRuntime = UnsupportedHotkeyRuntime;

#[cfg(target_os = "macos")]
impl MacosHotkeyRuntime {
    fn new(
        app: AppHandle,
        emergency_stop: SafetyStopSignal,
        emergency_generation: Arc<AtomicU64>,
        trigger_dispatch: TriggerDispatch,
    ) -> Self {
        let emergency_registered = Arc::new(AtomicBool::new(false));
        let emergency_pending = emergency_stop.pending.clone();
        let emergency_signal_epoch = emergency_stop.signal_epoch.clone();
        let emergency_callback = emergency_stop.clone();
        let emergency_stop_status = Arc::new(RwLock::new(EmergencyStopHotkeyStatus {
            hotkey: emergency_stop_display(ShortcutPlatform::Macos),
            generation: emergency_generation.load(Ordering::SeqCst),
            registered: false,
            error: Some("emergency stop hotkey has not been registered yet".into()),
        }));

        // The emergency registration is deliberately the first native ownership
        // attempted by this runtime. Ordinary bindings are not touched here.
        let registration = app.global_shortcut().on_shortcut(
            DEFAULT_EMERGENCY_STOP_HOTKEY,
            move |_app, _shortcut, event| {
                if event.state == ShortcutState::Pressed {
                    let _ = emergency_callback.signal_emergency();
                }
            },
        );
        let status = macos_emergency_registration_status(
            registration.map_err(|error| error.to_string()),
            emergency_generation.load(Ordering::SeqCst),
        );
        emergency_registered.store(status.registered, Ordering::SeqCst);
        *emergency_stop_status.write() = status.clone();
        if let Some(error) = &status.error {
            let _ = app.emit("error", format!("emergency stop unavailable: {error}"));
        }
        let _ = app.emit("emergency-stop:status", status);

        Self {
            app,
            emergency_stop_status,
            registration_statuses: Arc::new(RwLock::new(Vec::new())),
            emergency_generation,
            emergency_registered,
            emergency_pending,
            emergency_signal_epoch,
            trigger_dispatch,
            ordinary: Arc::new(Mutex::new(Vec::new())),
            shutdown_started: Arc::new(AtomicBool::new(false)),
        }
    }

    fn refresh(&self, bindings: Vec<HotkeyBinding>) -> Result<HotkeyRefreshOutcome, String> {
        if self.shutdown_started.load(Ordering::SeqCst) {
            return Err("macOS hotkey runtime is shutting down".into());
        }

        let app = self.app.clone();
        let emergency_pending = self.emergency_pending();
        let emergency_epoch = self.emergency_epoch();
        let dispatch = self.trigger_dispatch();
        let activation_revision = dispatch.next_completion_revision();
        let (statuses, mut registration_errors) = refresh_macos_hotkey_bindings(
            &mut self.ordinary.lock(),
            bindings,
            |shortcut| {
                app.global_shortcut()
                    .unregister(*shortcut)
                    .map_err(|error| error.to_string())
            },
            |shortcut, binding| {
                let binding = binding.clone();
                let pending = emergency_pending.clone();
                let epoch = emergency_epoch.clone();
                let trigger_dispatch = dispatch.clone();
                app.global_shortcut()
                    .on_shortcut(shortcut, move |_app, _shortcut, event| {
                        if event.state != ShortcutState::Pressed {
                            return;
                        }
                        if let Some((generation, trigger_revision)) =
                            trigger_event_snapshot_at_revision(
                                &pending,
                                &epoch,
                                trigger_dispatch.event_revision(),
                                activation_revision,
                            )
                        {
                            trigger_dispatch.emit_fired(
                                &binding.macro_id,
                                format!("hotkey:{}", binding.combo),
                                generation,
                                trigger_revision,
                                None,
                            );
                        }
                    })
                    .map_err(|error| error.to_string())
            },
        );
        *self.registration_statuses.write() = statuses;
        let statuses = self.registration_statuses.read().clone();
        let _ = self.app.emit("trigger:status", statuses.clone());
        registration_errors.extend(statuses.iter().filter_map(|status| {
            status
                .error
                .as_ref()
                .map(|error| format!("{} ({error})", status.combo))
        }));
        Ok(HotkeyRefreshOutcome {
            registration_errors,
        })
    }

    fn emergency_stop_hotkey_status(&self) -> EmergencyStopHotkeyStatus {
        let mut status = self.emergency_stop_status.read().clone();
        status.generation = self.emergency_generation.load(Ordering::SeqCst);
        status
    }

    fn registration_statuses(&self) -> Vec<HotkeyRegistrationStatus> {
        self.registration_statuses.read().clone()
    }

    fn emergency_pending(&self) -> Arc<AtomicBool> {
        self.emergency_pending.clone()
    }

    fn emergency_epoch(&self) -> Arc<AtomicU64> {
        self.emergency_signal_epoch.clone()
    }

    fn trigger_dispatch(&self) -> TriggerDispatch {
        self.trigger_dispatch.clone()
    }

    fn shutdown(&self) -> Result<(), String> {
        self.shutdown_started.store(true, Ordering::SeqCst);
        let mut errors = Vec::new();
        let mut ordinary = self.ordinary.lock();
        ordinary.retain(|registered| {
            match self.app.global_shortcut().unregister(registered.shortcut) {
                Ok(()) => false,
                Err(error) => {
                    errors.push(format!(
                        "failed to unregister ordinary hotkey {}: {error}",
                        registered.binding.combo
                    ));
                    true
                }
            }
        });
        drop(ordinary);

        if errors.is_empty()
            && self.ordinary.lock().is_empty()
            && self.emergency_registered.load(Ordering::SeqCst)
        {
            match self
                .app
                .global_shortcut()
                .unregister(DEFAULT_EMERGENCY_STOP_HOTKEY)
            {
                Ok(()) => self.emergency_registered.store(false, Ordering::SeqCst),
                Err(error) => errors.push(format!(
                    "failed to unregister the emergency stop hotkey: {error}"
                )),
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }
}

#[cfg(target_os = "macos")]
fn macos_emergency_registration_status(
    registration: Result<(), String>,
    generation: u64,
) -> EmergencyStopHotkeyStatus {
    match registration {
        Ok(()) => EmergencyStopHotkeyStatus {
            hotkey: emergency_stop_display(ShortcutPlatform::Macos),
            generation,
            registered: true,
            error: None,
        },
        Err(error) => EmergencyStopHotkeyStatus {
            hotkey: emergency_stop_display(ShortcutPlatform::Macos),
            generation,
            registered: false,
            error: Some(format!(
                "failed to register the emergency shortcut: {error}"
            )),
        },
    }
}

#[cfg(target_os = "macos")]
fn refresh_macos_hotkey_bindings(
    registered: &mut Vec<MacosRegisteredHotkey>,
    bindings: Vec<HotkeyBinding>,
    mut unregister: impl FnMut(&PluginShortcut) -> Result<(), String>,
    mut register: impl FnMut(PluginShortcut, &HotkeyBinding) -> Result<(), String>,
) -> (Vec<HotkeyRegistrationStatus>, Vec<String>) {
    let mut maintenance_errors = Vec::new();
    registered.retain(|existing| match unregister(&existing.shortcut) {
        Ok(()) => false,
        Err(error) => {
            maintenance_errors.push(format!(
                "{} (failed to unregister previous binding: {error})",
                existing.binding.combo
            ));
            true
        }
    });

    let mut statuses = Vec::with_capacity(bindings.len());
    for binding in bindings {
        let supported_mode = if binding.mode.is_some() {
            Err("start and stop or hold hotkeys are not supported on macOS".to_string())
        } else {
            Ok(())
        };
        let registration = supported_mode
            .and_then(|()| validate_registration(&binding.combo, ShortcutPlatform::Macos))
            .map(|shortcut| shortcut.storage_combo())
            .and_then(|combo| {
                combo
                    .parse::<PluginShortcut>()
                    .map_err(|error| format!("unsupported macOS global shortcut: {error}"))
            })
            .and_then(|shortcut| {
                register(shortcut, &binding)?;
                registered.push(MacosRegisteredHotkey {
                    shortcut,
                    binding: binding.clone(),
                });
                Ok(())
            });
        statuses.push(HotkeyRegistrationStatus {
            macro_id: binding.macro_id,
            combo: binding.combo,
            registered: registration.is_ok(),
            error: registration.err(),
        });
    }
    (statuses, maintenance_errors)
}

#[cfg(not(any(windows, target_os = "macos")))]
impl UnsupportedHotkeyRuntime {
    fn new(
        _app: AppHandle,
        _emergency_stop: SafetyStopSignal,
        emergency_generation: Arc<AtomicU64>,
        _trigger_dispatch: TriggerDispatch,
    ) -> Self {
        Self {
            registration_statuses: Arc::new(RwLock::new(Vec::new())),
            emergency_generation,
        }
    }

    fn refresh(&self, bindings: Vec<HotkeyBinding>) -> Result<HotkeyRefreshOutcome, String> {
        let unavailable = "global hotkeys are unsupported on this operating system";
        let statuses = bindings
            .into_iter()
            .map(|binding| HotkeyRegistrationStatus {
                macro_id: binding.macro_id,
                combo: binding.combo,
                registered: false,
                error: Some(unavailable.into()),
            })
            .collect::<Vec<_>>();
        let registration_errors = statuses
            .iter()
            .map(|status| format!("{} ({unavailable})", status.combo))
            .collect();
        *self.registration_statuses.write() = statuses;
        Ok(HotkeyRefreshOutcome {
            registration_errors,
        })
    }

    fn emergency_stop_hotkey_status(&self) -> EmergencyStopHotkeyStatus {
        EmergencyStopHotkeyStatus {
            hotkey: DEFAULT_EMERGENCY_STOP_HOTKEY.to_string(),
            generation: self.emergency_generation.load(Ordering::SeqCst),
            registered: false,
            error: Some("global emergency stop is unsupported on this operating system".into()),
        }
    }

    fn registration_statuses(&self) -> Vec<HotkeyRegistrationStatus> {
        self.registration_statuses.read().clone()
    }
}

#[cfg(target_os = "macos")]
impl HotkeyBackend for HotkeyRuntime {
    type Binding = HotkeyBinding;
    type RefreshOutcome = HotkeyRefreshOutcome;
    type Health = HotkeyBackendHealth;

    fn refresh(&self, bindings: Vec<HotkeyBinding>) -> Result<HotkeyRefreshOutcome, String> {
        HotkeyRuntime::refresh(self, bindings)
    }

    fn health(&self) -> HotkeyBackendHealth {
        HotkeyBackendHealth {
            emergency: self.emergency_stop_hotkey_status(),
            registrations: self.registration_statuses(),
        }
    }

    fn shutdown(&self) -> Result<(), String> {
        self.shutdown()
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
impl HotkeyBackend for HotkeyRuntime {
    type Binding = HotkeyBinding;
    type RefreshOutcome = HotkeyRefreshOutcome;
    type Health = HotkeyBackendHealth;

    fn refresh(&self, bindings: Vec<HotkeyBinding>) -> Result<HotkeyRefreshOutcome, String> {
        HotkeyRuntime::refresh(self, bindings)
    }

    fn health(&self) -> HotkeyBackendHealth {
        HotkeyBackendHealth {
            emergency: self.emergency_stop_hotkey_status(),
            registrations: self.registration_statuses(),
        }
    }

    fn shutdown(&self) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(windows)]
fn hotkey_thread(
    app: AppHandle,
    rx: mpsc::Receiver<HotkeyCommand>,
    emergency_stop: SafetyStopSignal,
    emergency_stop_status: Arc<RwLock<EmergencyStopHotkeyStatus>>,
    registration_statuses: Arc<RwLock<Vec<HotkeyRegistrationStatus>>>,
    ready_tx: mpsc::Sender<()>,
    trigger_dispatch: TriggerDispatch,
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
    let mut held = HeldHotkeys::default();

    let mut stop_epoch = emergency_stop.signal_epoch.load(Ordering::SeqCst);

    loop {
        let epoch = emergency_stop.signal_epoch.load(Ordering::SeqCst);
        if epoch != stop_epoch {
            stop_epoch = epoch;
            // A key that is still held must not start a macro after the stop.
            require_hotkey_release(&registered);
        }
        process_watched_presses(&registered, &mut held, &emergency_stop, &trigger_dispatch);
        process_hotkey_messages(
            &registered,
            &mut held,
            emergency_stop_registered,
            &emergency_stop,
            EMERGENCY_STOP_ID,
            &trigger_dispatch,
        );
        held.update(key_is_down);
        crate::emergency_keys::hotkey_presses().update(Instant::now(), key_is_down);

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

                    held.end_all();
                    crate::emergency_keys::hotkey_presses().watch(
                        registered
                            .values()
                            .filter(|binding| binding.mode == Some(TriggerMode::Toggle))
                            .filter_map(hotkey_keys)
                            .collect(),
                    );
                    // Windows can report the next repeat of a held key as a new
                    // press of its new registration.
                    require_hotkey_release(&registered);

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
                    let _ = reply_tx.send(Ok(HotkeyRefreshOutcome {
                        registration_errors: errors,
                    }));
                }
                HotkeyCommand::Shutdown { reply_tx } => {
                    for id in registered.keys().copied().collect::<Vec<_>>() {
                        unsafe {
                            UnregisterHotKey(null_mut(), id);
                        }
                    }
                    if emergency_stop_registered {
                        unsafe {
                            UnregisterHotKey(null_mut(), EMERGENCY_STOP_ID);
                        }
                    }
                    registered.clear();
                    held.end_all();
                    let _ = reply_tx.send(());
                    break;
                }
            }
        }

        thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(windows)]
fn require_hotkey_release(registered: &HashMap<i32, HotkeyBinding>) {
    let down = registered
        .values()
        .filter_map(hotkey_keys)
        .map(|keys| keys.vk)
        .filter(|vk| key_is_down(*vk));
    crate::emergency_keys::hotkey_presses().require_release(down);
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
fn key_is_down(vk: u32) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

    unsafe { GetAsyncKeyState(vk as i32) < 0 }
}

#[cfg(windows)]
fn process_hotkey_messages(
    registered: &HashMap<i32, HotkeyBinding>,
    held: &mut HeldHotkeys,
    emergency_stop_registered: bool,
    emergency_stop: &SafetyStopSignal,
    emergency_stop_id: i32,
    trigger_dispatch: &TriggerDispatch,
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
                    if !crate::emergency_keys::take_already_handled_press() {
                        let _ = emergency_stop.signal_emergency();
                    }
                } else if let Some(binding) = registered.get(&id) {
                    // The key watch sees a press before Windows reports it.
                    process_watched_presses(registered, held, emergency_stop, trigger_dispatch);
                    let vk = (msg.lParam as u32 >> 16) & 0xFFFF;
                    if crate::emergency_keys::is_own_press(vk, msg.time) {
                        // A plain start hotkey of another macro still works, because
                        // macros made with 1.1.0 can use it to start each other.
                        if binding.mode.is_none() {
                            start_after_current(
                                binding,
                                vk,
                                msg.time,
                                emergency_stop,
                                trigger_dispatch,
                            );
                        }
                    } else if crate::emergency_keys::hotkey_presses().accept(vk, msg.time) {
                        press_hotkey(
                            binding,
                            vk,
                            msg.time,
                            held,
                            emergency_stop,
                            trigger_dispatch,
                        );
                    }
                }
            } else {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

/// Handles the presses that the key watch reported during playback.
#[cfg(windows)]
fn process_watched_presses(
    registered: &HashMap<i32, HotkeyBinding>,
    held: &mut HeldHotkeys,
    emergency_stop: &SafetyStopSignal,
    trigger_dispatch: &TriggerDispatch,
) {
    let presses = crate::emergency_keys::hotkey_presses().take_watched_presses();
    for (keys, time) in presses {
        if let Some(binding) = registered
            .values()
            .find(|binding| hotkey_keys(binding) == Some(keys))
        {
            press_hotkey(
                binding,
                keys.vk,
                time,
                held,
                emergency_stop,
                trigger_dispatch,
            );
        }
    }
}

#[cfg(windows)]
fn hotkey_keys(binding: &HotkeyBinding) -> Option<HotkeyKeys> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::MOD_NOREPEAT;

    parse_hotkey(&binding.combo).ok().map(|parsed| HotkeyKeys {
        vk: parsed.vk,
        modifiers: parsed.modifiers & !MOD_NOREPEAT,
    })
}

#[cfg(windows)]
fn press_hotkey(
    binding: &HotkeyBinding,
    vk: u32,
    time: u32,
    held: &mut HeldHotkeys,
    emergency_stop: &SafetyStopSignal,
    trigger_dispatch: &TriggerDispatch,
) {
    let Some(snapshot) = hotkey_event_snapshot(time, emergency_stop, trigger_dispatch) else {
        return;
    };
    if let Some(ended) = trigger_dispatch.press(
        &binding.macro_id,
        format!("hotkey:{}", binding.combo),
        binding.mode,
        snapshot,
    ) {
        crate::emergency_keys::end_on_release(vk, ended.clone());
        held.hold(vk, ended);
    }
}

/// Handles a plain start hotkey that a macro sent. The macro is usually still
/// running, because it has yet to release the key.
#[cfg(windows)]
fn start_after_current(
    binding: &HotkeyBinding,
    vk: u32,
    time: u32,
    emergency_stop: &SafetyStopSignal,
    trigger_dispatch: &TriggerDispatch,
) {
    let Some(snapshot) = hotkey_event_snapshot(time, emergency_stop, trigger_dispatch) else {
        return;
    };
    let start = {
        let dispatch = trigger_dispatch.clone();
        let macro_id = binding.macro_id.clone();
        let source = format!("hotkey:{}", binding.combo);
        move || {
            dispatch.press(&macro_id, source, None, snapshot);
        }
    };
    if let Err(error) = trigger_dispatch.playback.start_after_current(
        &binding.macro_id,
        vk,
        crate::emergency_keys::last_sent_press(),
        Box::new(start),
    ) {
        let _ = trigger_dispatch.app.emit("error", error);
    }
}

#[cfg(windows)]
fn hotkey_event_snapshot(
    time: u32,
    emergency_stop: &SafetyStopSignal,
    trigger_dispatch: &TriggerDispatch,
) -> Option<(u64, u64)> {
    trigger_event_snapshot(
        &emergency_stop.pending,
        &emergency_stop.signal_epoch,
        trigger_dispatch,
    )
    .filter(|_| !crate::emergency_keys::is_from_before_stop(time))
}

fn trigger_event_snapshot(
    emergency_stop_pending: &AtomicBool,
    emergency_epoch: &AtomicU64,
    trigger_dispatch: &TriggerDispatch,
) -> Option<(u64, u64)> {
    let generation = trigger_event_generation(emergency_stop_pending, emergency_epoch)?;
    let trigger_revision = trigger_dispatch.event_revision()?;
    (!emergency_stop_pending.load(Ordering::SeqCst)).then_some((generation, trigger_revision))
}

#[cfg(target_os = "macos")]
fn trigger_event_snapshot_at_revision(
    emergency_stop_pending: &AtomicBool,
    emergency_epoch: &AtomicU64,
    current_revision: Option<u64>,
    expected_revision: u64,
) -> Option<(u64, u64)> {
    let generation = trigger_event_generation(emergency_stop_pending, emergency_epoch)?;
    (current_revision == Some(expected_revision) && !emergency_stop_pending.load(Ordering::SeqCst))
        .then_some((generation, expected_revision))
}

fn trigger_event_generation(
    emergency_stop_pending: &AtomicBool,
    emergency_epoch: &AtomicU64,
) -> Option<u64> {
    if emergency_stop_pending.load(Ordering::SeqCst) {
        return None;
    }
    let generation = emergency_epoch.load(Ordering::SeqCst);
    (!emergency_stop_pending.load(Ordering::SeqCst)).then_some(generation)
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

fn validate_hotkey_combo(combo: &str) -> Result<(), String> {
    let platform = current_shortcut_platform()
        .ok_or_else(|| "global hotkeys are unsupported on this operating system".to_string())?;
    validate_registration(combo, platform).map(|_| ())
}

#[cfg(windows)]
fn parse_hotkey(combo: &str) -> Result<ParsedHotkey, String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

    let mut modifiers = MOD_NOREPEAT;
    let shortcut = parse_shortcut(combo, ShortcutPlatform::Windows)?;
    for modifier in shortcut.modifiers() {
        match modifier {
            ShortcutModifier::Control => modifiers |= MOD_CONTROL,
            ShortcutModifier::AltOption => modifiers |= MOD_ALT,
            ShortcutModifier::Shift => modifiers |= MOD_SHIFT,
            ShortcutModifier::Windows => modifiers |= MOD_WIN,
            ShortcutModifier::Command | ShortcutModifier::Function => {
                return Err("unsupported Windows hotkey modifier".into())
            }
        }
    }
    let vk = parse_vk(&shortcut.key().to_ascii_lowercase())?;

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

#[cfg(test)]
mod safety_stop_tests {
    use std::sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc,
    };

    use super::{SafetyStopCause, SafetyStopSignal};

    #[cfg(not(any(windows, target_os = "macos")))]
    use super::HotkeyRuntime;
    #[cfg(not(any(windows, target_os = "macos")))]
    use parking_lot::RwLock;

    #[test]
    fn platform_transition_advances_generation_and_preserves_its_reason() {
        let (tx, rx) = mpsc::channel();
        let safety_stop = SafetyStopSignal {
            tx,
            signal_epoch: Arc::new(AtomicU64::new(4)),
            pending: Arc::new(AtomicBool::new(false)),
        };

        safety_stop
            .signal_platform_transition("the active GUI session resigned".into())
            .unwrap();

        assert_eq!(safety_stop.signal_epoch.load(Ordering::SeqCst), 5);
        assert!(safety_stop.pending.load(Ordering::SeqCst));
        let queued = rx.try_recv().expect("platform stop should be queued");
        assert_eq!(queued.generation, 5);
        assert!(matches!(
            queued.cause,
            SafetyStopCause::PlatformTransition(reason)
                if reason == "the active GUI session resigned"
        ));
    }

    #[test]
    fn permission_loss_is_distinct_from_a_lifecycle_transition() {
        let (tx, rx) = mpsc::channel();
        let safety_stop = SafetyStopSignal {
            tx,
            signal_epoch: Arc::new(AtomicU64::new(2)),
            pending: Arc::new(AtomicBool::new(false)),
        };

        safety_stop
            .signal_permission_loss("Input Monitoring permission was revoked".into())
            .unwrap();

        let queued = rx
            .try_recv()
            .expect("permission-loss stop should be queued");
        assert_eq!(queued.generation, 3);
        assert!(matches!(
            queued.cause,
            SafetyStopCause::PermissionLoss(reason)
                if reason == "Input Monitoring permission was revoked"
        ));
    }

    #[test]
    fn recording_discontinuity_uses_the_shared_safety_stop_generation() {
        let (tx, rx) = mpsc::channel();
        let epoch = Arc::new(AtomicU64::new(4));
        let pending = Arc::new(AtomicBool::new(false));
        let signal = SafetyStopSignal::new(tx, epoch.clone(), pending.clone());

        signal
            .signal_recording_discontinuity("capture queue overflowed".into())
            .unwrap();

        assert!(pending.load(Ordering::SeqCst));
        assert_eq!(epoch.load(Ordering::SeqCst), 5);
        let request = rx.recv().unwrap();
        assert_eq!(request.generation, 5);
        assert!(matches!(
            request.cause,
            SafetyStopCause::RecordingDiscontinuity(reason)
                if reason == "capture queue overflowed"
        ));
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    #[test]
    fn non_windows_hotkey_health_reports_the_committed_safety_generation() {
        let generation = Arc::new(AtomicU64::new(11));
        let runtime = HotkeyRuntime {
            registration_statuses: Arc::new(RwLock::new(Vec::new())),
            emergency_generation: generation.clone(),
        };

        assert_eq!(runtime.emergency_stop_hotkey_status().generation, 11);
        generation.store(12, Ordering::SeqCst);
        assert_eq!(runtime.emergency_stop_hotkey_status().generation, 12);
    }
}

#[cfg(all(test, target_os = "macos"))]
mod macos_hotkey_tests {
    use super::*;

    #[test]
    fn refresh_is_fault_isolated_and_keeps_only_successful_bindings() {
        let mut registered = Vec::new();
        let bindings = vec![
            HotkeyBinding {
                macro_id: "ok".into(),
                combo: "Cmd+P".into(),
                mode: None,
            },
            HotkeyBinding {
                macro_id: "bad".into(),
                combo: "Fn+F1".into(),
                mode: None,
            },
            HotkeyBinding {
                macro_id: "collision".into(),
                combo: DEFAULT_EMERGENCY_STOP_HOTKEY.into(),
                mode: None,
            },
            HotkeyBinding {
                macro_id: "native-failure".into(),
                combo: "Shift+F8".into(),
                mode: None,
            },
        ];
        let (statuses, maintenance_errors) = refresh_macos_hotkey_bindings(
            &mut registered,
            bindings,
            |_| Ok(()),
            |_, binding| {
                (binding.macro_id != "native-failure")
                    .then_some(())
                    .ok_or_else(|| "native registration failed".into())
            },
        );

        assert!(maintenance_errors.is_empty());
        assert!(statuses[0].registered);
        assert!(statuses[1]
            .error
            .as_deref()
            .is_some_and(|error| error.contains("Function")));
        assert!(statuses[2]
            .error
            .as_deref()
            .is_some_and(|error| error.contains("reserved")));
        assert!(statuses[3]
            .error
            .as_deref()
            .is_some_and(|error| error.contains("native registration failed")));
        assert_eq!(registered.len(), 1);
        assert_eq!(registered[0].binding.macro_id, "ok");
    }

    #[test]
    fn emergency_registration_failures_are_visible_and_never_report_health() {
        let success = macos_emergency_registration_status(Ok(()), 7);
        assert!(success.registered);
        assert_eq!(success.generation, 7);
        assert_eq!(success.hotkey, "Control+Option+Escape");

        for error in [
            "already registered",
            "permission denied",
            "backend unavailable",
        ] {
            let failed = macos_emergency_registration_status(Err(error.into()), 8);
            assert!(!failed.registered);
            assert_eq!(failed.generation, 8);
            assert!(failed
                .error
                .as_deref()
                .is_some_and(|value| value.contains(error)));
        }
    }

    #[test]
    fn refresh_attempts_every_unregister_without_touching_emergency_identity() {
        let ordinary: PluginShortcut = "Cmd+P".parse().unwrap();
        let second: PluginShortcut = "Shift+F8".parse().unwrap();
        let mut registered = vec![
            MacosRegisteredHotkey {
                shortcut: ordinary,
                binding: HotkeyBinding {
                    macro_id: "one".into(),
                    combo: "Cmd+P".into(),
                    mode: None,
                },
            },
            MacosRegisteredHotkey {
                shortcut: second,
                binding: HotkeyBinding {
                    macro_id: "two".into(),
                    combo: "Shift+F8".into(),
                    mode: None,
                },
            },
        ];
        let mut attempted = Vec::new();
        let (_, errors) = refresh_macos_hotkey_bindings(
            &mut registered,
            Vec::new(),
            |shortcut| {
                attempted.push(shortcut.id);
                if shortcut.id == ordinary.id {
                    Err("busy".into())
                } else {
                    Ok(())
                }
            },
            |_, _| unreachable!(),
        );

        assert_eq!(attempted.len(), 2);
        assert_eq!(registered.len(), 1);
        assert_eq!(registered[0].shortcut, ordinary);
        assert_eq!(errors.len(), 1);
        let emergency: PluginShortcut = DEFAULT_EMERGENCY_STOP_HOTKEY.parse().unwrap();
        assert!(!attempted.contains(&emergency.id));
    }

    #[test]
    fn emergency_signal_commits_pending_and_epoch_before_queue_delivery() {
        let (tx, rx) = mpsc::channel();
        let epoch = Arc::new(AtomicU64::new(9));
        let pending = Arc::new(AtomicBool::new(false));
        let signal = SafetyStopSignal::new(tx, epoch.clone(), pending.clone());

        signal.signal_emergency().unwrap();

        assert!(pending.load(Ordering::SeqCst));
        assert_eq!(epoch.load(Ordering::SeqCst), 10);
        assert_eq!(rx.recv().unwrap().generation, 10);
    }

    #[test]
    fn macos_binding_cap_preserves_emergency_capacity() {
        validate_hotkey_binding_count(MAX_HOTKEY_BINDINGS).unwrap();
        assert!(validate_hotkey_binding_count(MAX_HOTKEY_BINDINGS + 1)
            .unwrap_err()
            .contains("too many global hotkey triggers"));
    }

    #[test]
    fn refresh_revision_rejects_stale_ordinary_shortcut_callbacks() {
        let mut state = TriggerDispatchState::new();
        let pending = AtomicBool::new(false);
        let epoch = AtomicU64::new(5);
        state.begin_refresh();
        state.complete_refresh(true);
        let registered_revision = state.event_revision().unwrap();
        assert_eq!(
            trigger_event_snapshot_at_revision(
                &pending,
                &epoch,
                state.event_revision(),
                registered_revision,
            ),
            Some((5, registered_revision))
        );

        state.begin_refresh();
        assert_eq!(
            trigger_event_snapshot_at_revision(
                &pending,
                &epoch,
                state.event_revision(),
                registered_revision,
            ),
            None
        );
        state.complete_refresh(true);
        assert_eq!(
            trigger_event_snapshot_at_revision(
                &pending,
                &epoch,
                state.event_revision(),
                registered_revision,
            ),
            None
        );
    }

    #[test]
    fn preflighted_macos_shortcut_revision_survives_activation() {
        let mut state = TriggerDispatchState::new();
        let pending = AtomicBool::new(false);
        let epoch = AtomicU64::new(5);
        state.begin_refresh();
        let registered_revision = state.next_completion_revision();
        state.complete_refresh(false);

        assert_eq!(state.event_revision(), None);
        assert_eq!(state.revision, registered_revision);
        state.activate().unwrap();
        assert_eq!(state.event_revision(), Some(registered_revision));
        assert_eq!(
            trigger_event_snapshot_at_revision(
                &pending,
                &epoch,
                state.event_revision(),
                registered_revision,
            ),
            Some((5, registered_revision))
        );
    }

    #[test]
    fn emergency_pending_closes_the_ordinary_callback_gate() {
        let pending = AtomicBool::new(false);
        let epoch = AtomicU64::new(12);
        assert_eq!(trigger_event_generation(&pending, &epoch), Some(12));

        pending.store(true, Ordering::SeqCst);
        epoch.store(13, Ordering::SeqCst);
        assert_eq!(trigger_event_generation(&pending, &epoch), None);
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn hotkey_shutdown_timeout_retains_worker_for_retry() {
        let (tx, rx) = mpsc::channel();
        let (finished_tx, finished_rx) = mpsc::channel();
        let (allow_finish_tx, allow_finish_rx) = mpsc::channel();
        let join = thread::spawn(move || {
            let Ok(HotkeyCommand::Shutdown { reply_tx }) = rx.recv() else {
                return;
            };
            allow_finish_rx.recv().unwrap();
            let _ = reply_tx.send(());
            let _ = finished_tx.send(());
        });
        let runtime = HotkeyRuntime {
            tx,
            emergency_stop_status: Arc::new(RwLock::new(EmergencyStopHotkeyStatus {
                hotkey: DEFAULT_EMERGENCY_STOP_HOTKEY.into(),
                generation: 0,
                registered: false,
                error: Some("test".into()),
            })),
            registration_statuses: Arc::new(RwLock::new(Vec::new())),
            emergency_generation: Arc::new(AtomicU64::new(0)),
            join: Arc::new(Mutex::new(Some(join))),
        };

        assert!(runtime
            .shutdown_with_timeout(Duration::from_millis(1))
            .unwrap_err()
            .contains("timed out"));
        assert!(runtime.join.lock().is_some());
        allow_finish_tx.send(()).unwrap();
        finished_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        while !runtime
            .join
            .lock()
            .as_ref()
            .is_some_and(thread::JoinHandle::is_finished)
        {
            thread::yield_now();
        }
        runtime
            .shutdown_with_timeout(Duration::from_secs(1))
            .unwrap();
        assert!(runtime.join.lock().is_none());
    }

    #[test]
    fn parses_common_hotkey() {
        let parsed = parse_hotkey("Ctrl+Alt+P").unwrap();
        assert_eq!(parsed.vk, 'P' as u32);
        assert_ne!(parsed.modifiers, 0);
    }

    #[test]
    fn windows_registration_keeps_win_and_rejects_macos_modifiers() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::MOD_WIN;

        let parsed = parse_hotkey("Win+P").unwrap();
        assert_ne!(parsed.modifiers & MOD_WIN, 0);
        assert!(parse_hotkey("Command+P").is_err());
        assert!(parse_hotkey("Option+P").is_err());
        assert!(parse_hotkey("Function+F1").is_err());
    }

    #[test]
    fn rejects_multiple_keys() {
        assert!(parse_hotkey("Ctrl+A+B").is_err());
    }

    #[test]
    fn rejects_empty_and_unsupported_trigger_bindings() {
        assert!(validate_trigger(&TriggerSpec::Hotkey {
            combo: " ".into(),
            mode: None,
        })
        .is_err());
        assert!(validate_trigger(&TriggerSpec::GamepadButton {
            device: None,
            button: "LaunchMissiles".into(),
            mode: None,
        })
        .is_err());
        assert!(validate_trigger(&TriggerSpec::GamepadButton {
            device: Some(" ".into()),
            button: "South".into(),
            mode: None,
        })
        .is_err());
    }

    #[test]
    fn accepts_supported_gamepad_binding() {
        assert!(validate_trigger(&TriggerSpec::GamepadButton {
            device: None,
            button: "South".into(),
            mode: None,
        })
        .is_ok());
    }

    #[test]
    fn canonicalizes_supported_gamepad_button_whitespace_and_case() {
        let mut profile = MacroProfile::empty("Canonical gamepad");
        profile.trigger = TriggerSpec::GamepadButton {
            device: None,
            button: " south ".into(),
            mode: None,
        };

        assert!(validate_trigger(&profile.trigger).is_ok());
        let bindings = gamepad_bindings(&[profile]);
        assert_eq!(bindings[0].button, "South");
        assert!(bindings[0].validation_error.is_none());
    }

    #[test]
    fn invalid_legacy_gamepad_binding_does_not_disable_valid_binding() {
        let state = GamepadRuntimeState {
            revision: 7,
            availability: GamepadAvailability::Available,
            error: None,
            devices: Vec::new(),
            bindings: vec![
                GamepadBinding {
                    macro_id: "valid".into(),
                    device: None,
                    button: "South".into(),
                    mode: None,
                    validation_error: None,
                },
                GamepadBinding {
                    macro_id: "legacy-invalid".into(),
                    device: None,
                    button: "LaunchMissiles".into(),
                    mode: None,
                    validation_error: Some("unsupported gamepad button 'LaunchMissiles'".into()),
                },
            ],
        };

        let status = gamepad_status_snapshot(&state);

        assert_eq!(status.revision, 7);
        assert!(status.registrations[0].registered);
        assert!(!status.registrations[1].registered);
        assert!(status.registrations[1]
            .error
            .as_deref()
            .unwrap()
            .contains("unsupported gamepad button"));
    }

    #[test]
    fn gamepad_initialization_failure_is_retained_for_startup_queries() {
        let status = gamepad_status_snapshot(&GamepadRuntimeState {
            revision: 3,
            availability: GamepadAvailability::Unavailable,
            error: Some("gamepad support unavailable: driver failed".into()),
            devices: Vec::new(),
            bindings: vec![GamepadBinding {
                macro_id: "bound".into(),
                device: None,
                button: "South".into(),
                mode: None,
                validation_error: None,
            }],
        });

        assert_eq!(status.availability, GamepadAvailability::Unavailable);
        assert!(status.restart_required);
        assert!(!status.registrations[0].registered);
        assert_eq!(status.registrations[0].error, status.error);
    }

    #[test]
    fn stored_gamepad_bindings_keep_device_selectors_inactive() {
        let mut valid = MacroProfile::empty("Valid");
        valid.trigger = TriggerSpec::GamepadButton {
            device: None,
            button: "South".into(),
            mode: None,
        };
        let mut device_specific = MacroProfile::empty("Device specific");
        device_specific.trigger = TriggerSpec::GamepadButton {
            device: Some("session:old:gilrs:GamepadId(0)".into()),
            button: "South".into(),
            mode: None,
        };
        let mut invalid = MacroProfile::empty("Invalid");
        invalid.trigger = TriggerSpec::GamepadButton {
            device: None,
            button: "LaunchMissiles".into(),
            mode: None,
        };
        let bindings = gamepad_bindings(&[valid, device_specific, invalid]);

        assert_eq!(bindings.len(), 3);
        assert!(bindings[0].validation_error.is_none());
        assert!(bindings[1]
            .validation_error
            .as_deref()
            .unwrap()
            .contains("device-specific gamepad triggers are not supported"));
        assert!(bindings[2]
            .validation_error
            .as_deref()
            .unwrap()
            .contains("unsupported gamepad button"));
    }

    #[test]
    fn legacy_device_selector_is_inactive_and_visible_as_unavailable() {
        let mut profile = MacroProfile::empty("Legacy selector");
        profile.trigger = TriggerSpec::GamepadButton {
            device: Some("Xbox Wireless Controller".into()),
            button: "South".into(),
            mode: None,
        };
        let status = gamepad_status_snapshot(&GamepadRuntimeState {
            revision: 1,
            availability: GamepadAvailability::Available,
            error: None,
            devices: vec![GamepadInfo {
                id: "session:current-session:gilrs:GamepadId(0)".into(),
                name: "Xbox Wireless Controller".into(),
                power: None,
            }],
            bindings: gamepad_bindings(&[profile]),
        });

        assert!(!status.registrations[0].registered);
        assert!(status.registrations[0]
            .error
            .as_deref()
            .unwrap()
            .contains("device-specific gamepad triggers are not supported"));
    }

    #[test]
    fn trigger_dispatch_rejects_stale_and_failed_revisions() {
        let mut state = TriggerDispatchState::new();
        state.begin_refresh();
        state.complete_refresh(true);
        let active_revision = state.event_revision().unwrap();
        assert!(state.validate_event(active_revision).is_ok());

        state.begin_refresh();
        state.complete_refresh(true);
        assert!(state
            .validate_event(active_revision)
            .unwrap_err()
            .contains("configuration changed"));

        state.fail("persisted trigger restoration failed".into());
        assert!(state.event_revision().is_none());
        assert!(state
            .validate_event(state.revision)
            .unwrap_err()
            .contains("persisted trigger restoration failed"));
    }

    #[test]
    fn successful_preflight_stays_suspended_until_activation() {
        let mut state = TriggerDispatchState::new();
        state.begin_refresh();
        state.complete_refresh(false);
        assert!(state.event_revision().is_none());

        state.activate().unwrap();
        assert_eq!(state.event_revision(), Some(state.revision));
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
                    mode: None,
                },
                HotkeyBinding {
                    macro_id: "macro-b".into(),
                    combo: "Ctrl+Alt+B".into(),
                    mode: None,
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
    fn unchanged_unavailable_hotkeys_do_not_block_incremental_recovery() {
        let baseline = vec![
            HotkeyRegistrationStatus {
                macro_id: "macro-a".into(),
                combo: "Ctrl+Alt+A".into(),
                registered: false,
                error: Some("already registered".into()),
            },
            HotkeyRegistrationStatus {
                macro_id: "macro-b".into(),
                combo: "Ctrl+Alt+B".into(),
                registered: false,
                error: Some("already registered".into()),
            },
        ];
        let unavailable_before = unavailable_hotkey_bindings(&baseline);
        let after_clearing_a = vec![HotkeyRegistrationStatus {
            macro_id: "macro-b".into(),
            combo: " ctrl+alt+b ".into(),
            registered: false,
            error: Some("already registered".into()),
        }];

        assert!(newly_unavailable_hotkeys(&unavailable_before, &after_clearing_a).is_empty());
    }

    #[test]
    fn new_or_changed_unavailable_hotkey_still_blocks_candidate() {
        let baseline = vec![HotkeyRegistrationStatus {
            macro_id: "macro-a".into(),
            combo: "Ctrl+Alt+A".into(),
            registered: false,
            error: Some("already registered".into()),
        }];
        let unavailable_before = unavailable_hotkey_bindings(&baseline);
        let candidate = vec![
            HotkeyRegistrationStatus {
                macro_id: "macro-a".into(),
                combo: "Ctrl+Alt+C".into(),
                registered: false,
                error: Some("already registered".into()),
            },
            HotkeyRegistrationStatus {
                macro_id: "manual-unrelated".into(),
                combo: "Ctrl+Alt+M".into(),
                registered: true,
                error: None,
            },
        ];

        let errors = newly_unavailable_hotkeys(&unavailable_before, &candidate);
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("Ctrl+Alt+C"));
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
        assert!(validate_hotkey_combo("Ctrl+Alt+Esc")
            .unwrap_err()
            .contains("reserved for emergency stop"));
        assert!(validate_hotkey_combo("Control+Alt+Escape")
            .unwrap_err()
            .contains("reserved for emergency stop"));
        assert!(validate_hotkey_combo("Ctrl+Alt+P").is_ok());
        assert!(validate_hotkey_combo("Ctrl+Alt+Shift+Esc").is_ok());
    }

    #[test]
    fn rejects_reserved_hotkey_trigger_before_persistence() {
        let trigger = TriggerSpec::Hotkey {
            combo: "Ctrl+Alt+Esc".into(),
            mode: None,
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
        let (tx, rx) = mpsc::channel();
        let emergency_stop = SafetyStopSignal {
            tx,
            signal_epoch: Arc::new(epoch),
            pending: Arc::new(AtomicBool::new(false)),
        };

        emergency_stop.signal_emergency().unwrap();

        assert_eq!(emergency_stop.signal_epoch.load(Ordering::SeqCst), 8);
        assert!(emergency_stop.pending.load(Ordering::SeqCst));
        let queued = rx.try_recv().expect("emergency stop should be queued");
        assert_eq!(queued.generation, 8);
        assert!(matches!(queued.cause, SafetyStopCause::EmergencyHotkey));
        assert_eq!(
            trigger_event_generation(&emergency_stop.pending, &emergency_stop.signal_epoch),
            None
        );

        emergency_stop.signal_emergency().unwrap();
        assert_eq!(emergency_stop.signal_epoch.load(Ordering::SeqCst), 8);
        assert!(rx.try_recv().is_err());

        emergency_stop.pending.store(false, Ordering::SeqCst);
        assert_eq!(
            trigger_event_generation(&emergency_stop.pending, &emergency_stop.signal_epoch),
            Some(8)
        );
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
