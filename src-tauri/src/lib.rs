pub mod model;
mod platform;
mod playback;
mod storage;
mod triggers;

use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc,
    },
    thread,
};

#[cfg(feature = "native-test-harness")]
#[doc(hidden)]
pub mod native_test {
    use std::sync::{atomic::AtomicBool, Arc};

    use crate::{
        model::{InputStep, MacroProfile},
        playback,
    };

    pub fn run_profile(
        profile: MacroProfile,
        cancel: Arc<AtomicBool>,
        paused: Arc<AtomicBool>,
    ) -> Result<(), String> {
        playback::run_profile_for_native_test(profile, cancel, paused)
    }

    pub fn run_profile_with_input_guard(
        profile: MacroProfile,
        cancel: Arc<AtomicBool>,
        paused: Arc<AtomicBool>,
        before_input: impl FnMut(&InputStep) -> Result<(), String>,
    ) -> Result<(), String> {
        playback::run_profile_with_input_guard_for_native_test(
            profile,
            cancel,
            paused,
            before_input,
        )
    }

    pub fn run_profile_with_runtime_stop_during_input_guard(
        profile: MacroProfile,
        paused: Arc<AtomicBool>,
    ) -> Result<(), String> {
        playback::run_profile_with_runtime_stop_during_input_guard_for_native_test(profile, paused)
    }

    #[cfg(windows)]
    pub fn target_process_identity(process_id: u32) -> Option<(String, String)> {
        crate::platform::process_identity_for_native_test(process_id)
    }
}

use model::{
    EmergencyStopHotkeyStatus, EmergencyStopStatus, GamepadInfo, HotkeyRegistrationStatus,
    InputStep, MacroProfile, PlaybackState, PlaybackStatus, RecordingStatus, TargetWindow,
    TriggerSpec,
};
use parking_lot::Mutex;
use platform::Recorder;
use playback::PlaybackRuntime;
use storage::MacroStore;
use tauri::{AppHandle, Emitter, Manager, State};
use triggers::{TriggerRuntime, DEFAULT_EMERGENCY_STOP_HOTKEY};

pub struct AppState {
    store: MacroStore,
    recorder: Recorder,
    playback: PlaybackRuntime,
    triggers: TriggerRuntime,
    macro_transaction_gate: Arc<Mutex<()>>,
    record_play_gate: Arc<Mutex<()>>,
    emergency_signal_epoch: Arc<AtomicU64>,
    emergency_generation: Arc<AtomicU64>,
    emergency_commit_gate: Arc<Mutex<()>>,
    shutting_down: AtomicBool,
}

impl AppState {
    fn new(store: MacroStore, app: AppHandle) -> Self {
        let recorder = Recorder::new();
        let playback = PlaybackRuntime::new();
        let macro_transaction_gate = Arc::new(Mutex::new(()));
        let record_play_gate = Arc::new(Mutex::new(()));
        let emergency_signal_epoch = Arc::new(AtomicU64::new(0));
        let emergency_generation = Arc::new(AtomicU64::new(0));
        let emergency_commit_gate = Arc::new(Mutex::new(()));
        let (emergency_stop_tx, emergency_stop_rx) = mpsc::channel();
        spawn_emergency_stop_thread(
            app.clone(),
            recorder.clone(),
            playback.clone(),
            record_play_gate.clone(),
            emergency_stop_rx,
        );

        Self {
            store,
            recorder,
            playback: playback.clone(),
            triggers: TriggerRuntime::new(
                app,
                emergency_stop_tx,
                emergency_signal_epoch.clone(),
                emergency_generation.clone(),
                emergency_commit_gate.clone(),
                playback,
            ),
            macro_transaction_gate,
            record_play_gate,
            emergency_signal_epoch,
            emergency_generation,
            emergency_commit_gate,
            shutting_down: AtomicBool::new(false),
        }
    }

    fn shutdown(&self) -> Result<(), String> {
        if self.shutting_down.swap(true, Ordering::SeqCst) {
            return Ok(());
        }

        let _gate = self.record_play_gate.lock();
        self.playback.cancel_and_wait();
        self.recorder.discard_active().map(|_| ())
    }
}

#[tauri::command]
fn list_macros(state: State<'_, AppState>) -> Result<Vec<MacroProfile>, String> {
    Ok(state.store.list())
}

#[tauri::command]
fn save_macro(
    state: State<'_, AppState>,
    macro_profile: MacroProfile,
) -> Result<MacroProfile, String> {
    save_macro_and_refresh_triggers(&state, macro_profile)
}

#[tauri::command]
fn delete_macro(state: State<'_, AppState>, id: String) -> Result<bool, String> {
    let _transaction = state.macro_transaction_gate.lock();
    if state.recorder.is_active() {
        return Err("stop or discard the active recording before changing macros".into());
    }
    let previous_macros = state.store.list();
    let candidate_macros = previous_macros
        .iter()
        .filter(|profile| profile.id != id)
        .cloned()
        .collect::<Vec<_>>();
    let removed = state.store.delete(&id).map_err(|error| error.to_string())?;
    if !removed {
        return Ok(false);
    }

    match state.triggers.refresh(&candidate_macros) {
        Ok(()) => Ok(true),
        Err(error) => Err(rollback_store_and_triggers(
            &state,
            previous_macros,
            format!("failed to refresh triggers after deleting macro: {error}"),
        )),
    }
}

#[tauri::command]
fn start_recording(
    app: AppHandle,
    state: State<'_, AppState>,
    macro_id: String,
    expected_emergency_generation: u64,
) -> Result<RecordingStatus, String> {
    let _gate = state.record_play_gate.lock();
    ensure_app_running(&state)?;
    ensure_emergency_command_current(expected_emergency_generation, &state)?;
    state.triggers.ensure_emergency_stop_available()?;
    if state.playback.status().state != PlaybackState::Idle {
        return Err("stop playback before recording".into());
    }
    if state.store.get(&macro_id).is_none() {
        return Err(format!("macro '{macro_id}' was not found"));
    }

    state.recorder.start(app, macro_id)?;
    if let Err(error) = ensure_emergency_command_current(expected_emergency_generation, &state) {
        let _ = state.recorder.discard_active();
        return Err(error);
    }
    Ok(RecordingStatus {
        active: true,
        macro_id: state.recorder.macro_id(),
    })
}

#[tauri::command]
fn finish_recording(
    state: State<'_, AppState>,
    mut macro_profile: MacroProfile,
    expected_emergency_generation: u64,
) -> Result<MacroProfile, String> {
    let _gate = state.record_play_gate.lock();
    ensure_app_running(&state)?;
    let _transaction = state.macro_transaction_gate.lock();
    ensure_emergency_command_current(expected_emergency_generation, &state)?;

    validate_macro_profile(&state, &macro_profile)?;
    let previous_macros = state.store.list();
    macro_profile.steps = state.recorder.capture_for_finalization(&macro_profile.id)?;

    let emergency_commit = state.emergency_commit_gate.lock();
    if let Err(error) = ensure_emergency_command_current(expected_emergency_generation, &state) {
        drop(emergency_commit);
        return Err(error);
    }
    let save_result = state.store.save(macro_profile);
    drop(emergency_commit);

    match save_result {
        Ok(saved) => {
            let saved = refresh_triggers_after_saved_macro(&state, saved, previous_macros)?;
            state.recorder.complete_finalization();
            Ok(saved)
        }
        Err(error) => Err(error.to_string()),
    }
}

#[tauri::command]
fn stop_recording(state: State<'_, AppState>) -> Result<Vec<InputStep>, String> {
    let _gate = state.record_play_gate.lock();
    state.recorder.stop()
}

#[tauri::command]
fn discard_recording(state: State<'_, AppState>) -> Result<RecordingStatus, String> {
    let _gate = state.record_play_gate.lock();
    state.recorder.discard()?;
    Ok(RecordingStatus {
        active: false,
        macro_id: None,
    })
}

#[tauri::command]
fn play_macro(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    expected_emergency_generation: u64,
) -> Result<PlaybackStatus, String> {
    let _gate = state.record_play_gate.lock();
    ensure_app_running(&state)?;
    let _transaction = state.macro_transaction_gate.lock();
    ensure_emergency_command_current(expected_emergency_generation, &state)?;
    state.triggers.ensure_emergency_stop_available()?;
    if state.recorder.is_active() {
        return Err("stop or discard the active recording before playback".into());
    }

    let profile = state
        .store
        .get(&id)
        .ok_or_else(|| format!("macro '{id}' was not found"))?;
    state.playback.play(
        app,
        profile,
        state.emergency_signal_epoch.clone(),
        expected_emergency_generation,
    )
}

#[tauri::command]
fn pause_macro(app: AppHandle, state: State<'_, AppState>) -> Result<PlaybackStatus, String> {
    Ok(state.playback.toggle_pause(&app))
}

#[tauri::command]
fn stop_macro(app: AppHandle, state: State<'_, AppState>) -> Result<PlaybackStatus, String> {
    Ok(state.playback.stop(&app))
}

#[tauri::command]
fn list_targets() -> Result<Vec<TargetWindow>, String> {
    platform::list_targets()
}

#[tauri::command]
fn refresh_targets() -> Result<Vec<TargetWindow>, String> {
    platform::list_targets()
}

#[tauri::command]
fn bind_trigger(
    state: State<'_, AppState>,
    macro_profile: MacroProfile,
) -> Result<MacroProfile, String> {
    let _transaction = state.macro_transaction_gate.lock();
    save_macro_and_refresh_triggers_locked(&state, macro_profile)
}

#[tauri::command]
fn unbind_trigger(
    state: State<'_, AppState>,
    mut macro_profile: MacroProfile,
) -> Result<MacroProfile, String> {
    macro_profile.trigger = TriggerSpec::Manual;
    bind_trigger(state, macro_profile)
}

#[tauri::command]
fn list_gamepads(state: State<'_, AppState>) -> Result<Vec<GamepadInfo>, String> {
    Ok(state.triggers.list_gamepads())
}

#[tauri::command]
fn list_hotkey_statuses(
    state: State<'_, AppState>,
) -> Result<Vec<HotkeyRegistrationStatus>, String> {
    Ok(state.triggers.hotkey_registration_statuses())
}

#[tauri::command]
fn playback_status(state: State<'_, AppState>) -> Result<PlaybackStatus, String> {
    Ok(state.playback.status())
}

#[tauri::command]
fn recording_status(state: State<'_, AppState>) -> Result<RecordingStatus, String> {
    Ok(RecordingStatus {
        active: state.recorder.is_active(),
        macro_id: state.recorder.macro_id(),
    })
}

#[tauri::command]
fn emergency_stop_hotkey(state: State<'_, AppState>) -> Result<EmergencyStopHotkeyStatus, String> {
    Ok(state.triggers.emergency_stop_hotkey_status())
}

fn save_macro_and_refresh_triggers(
    state: &State<'_, AppState>,
    macro_profile: MacroProfile,
) -> Result<MacroProfile, String> {
    let _transaction = state.macro_transaction_gate.lock();
    save_macro_and_refresh_triggers_locked(state, macro_profile)
}

fn save_macro_and_refresh_triggers_locked(
    state: &State<'_, AppState>,
    macro_profile: MacroProfile,
) -> Result<MacroProfile, String> {
    if state.recorder.is_active() {
        return Err("stop or discard the active recording before changing macros".into());
    }
    validate_macro_profile(state, &macro_profile)?;
    let previous_macros = state.store.list();
    let saved = state
        .store
        .save(macro_profile)
        .map_err(|error| error.to_string())?;
    refresh_triggers_after_saved_macro(state, saved, previous_macros)
}

fn validate_macro_profile(
    state: &State<'_, AppState>,
    macro_profile: &MacroProfile,
) -> Result<(), String> {
    if !macro_profile.has_supported_schema_version() {
        return Err(format!(
            "macro '{}' uses unsupported schema version {}",
            macro_profile.name, macro_profile.schema_version
        ));
    }
    state.triggers.validate_profile(macro_profile)
}

fn refresh_triggers_after_saved_macro(
    state: &State<'_, AppState>,
    saved: MacroProfile,
    previous_macros: Vec<MacroProfile>,
) -> Result<MacroProfile, String> {
    let candidate_macros = macro_list_after_save(&previous_macros, saved.clone());
    match state.triggers.refresh(&candidate_macros) {
        Ok(()) => Ok(saved),
        Err(error) => Err(rollback_store_and_triggers(
            state,
            previous_macros,
            format!("failed to refresh triggers after saving macro: {error}"),
        )),
    }
}

fn rollback_store_and_triggers(
    state: &State<'_, AppState>,
    previous_macros: Vec<MacroProfile>,
    primary_error: String,
) -> String {
    match state.store.restore_snapshot(previous_macros.clone()) {
        Ok(()) => match state.triggers.refresh(&previous_macros) {
            Ok(()) => primary_error,
            Err(error) => format!(
                "{primary_error}; trigger rollback failed: {error}. Restart Auto Macro Clicker before using macro triggers"
            ),
        },
        Err(store_error) => {
            let current_macros = state.store.list();
            match state.triggers.refresh(&current_macros) {
                Ok(()) => format!(
                    "{primary_error}; store rollback failed: {store_error}. The committed macro state was retained"
                ),
                Err(trigger_error) => format!(
                    "{primary_error}; store rollback failed: {store_error}; trigger realignment failed: {trigger_error}. Restart Auto Macro Clicker before using macro triggers"
                ),
            }
        }
    }
}

fn macro_list_after_save(
    existing: &[MacroProfile],
    macro_profile: MacroProfile,
) -> Vec<MacroProfile> {
    let mut next = Vec::with_capacity(existing.len() + 1);
    let mut replaced = false;

    for item in existing {
        if item.id == macro_profile.id {
            next.push(macro_profile.clone());
            replaced = true;
        } else {
            next.push(item.clone());
        }
    }

    if !replaced {
        next.push(macro_profile);
    }

    next
}

fn spawn_emergency_stop_thread(
    app: AppHandle,
    recorder: Recorder,
    playback: PlaybackRuntime,
    record_play_gate: Arc<Mutex<()>>,
    rx: mpsc::Receiver<u64>,
) {
    thread::spawn(move || {
        while let Ok(generation) = rx.recv() {
            let _gate = record_play_gate.lock();
            let playback_status = playback.stop(&app);
            let recording_stopped = match recorder.discard_active() {
                Ok(recording_stopped) => recording_stopped,
                Err(error) => {
                    let _ = app.emit("error", error);
                    false
                }
            };

            let _ = app.emit(
                "emergency-stop:fired",
                EmergencyStopStatus {
                    hotkey: DEFAULT_EMERGENCY_STOP_HOTKEY.to_string(),
                    generation,
                    recording_stopped,
                    playback: playback_status,
                },
            );
        }
    });
}

fn ensure_emergency_command_current(
    expected_generation: u64,
    state: &AppState,
) -> Result<(), String> {
    let signal_epoch = state.emergency_signal_epoch.load(Ordering::SeqCst);
    let committed_generation = state.emergency_generation.load(Ordering::SeqCst);
    if emergency_command_is_current(expected_generation, signal_epoch, committed_generation) {
        Ok(())
    } else {
        Err("native input command was cancelled by emergency stop".into())
    }
}

fn ensure_app_running(state: &AppState) -> Result<(), String> {
    if state.shutting_down.load(Ordering::SeqCst) {
        Err("application is shutting down".into())
    } else {
        Ok(())
    }
}

fn emergency_command_is_current(
    expected_generation: u64,
    signal_epoch: u64,
    committed_generation: u64,
) -> bool {
    signal_epoch == expected_generation && committed_generation == expected_generation
}

pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_store::Builder::new().build())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            let store = MacroStore::open(data_dir.join("macros.json"))?;
            let state = AppState::new(store, app.handle().clone());
            if let Err(error) = state.triggers.refresh(&state.store.list()) {
                let _ = app.emit("error", error);
            }
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_macros,
            save_macro,
            delete_macro,
            start_recording,
            finish_recording,
            stop_recording,
            discard_recording,
            play_macro,
            pause_macro,
            stop_macro,
            list_targets,
            refresh_targets,
            bind_trigger,
            unbind_trigger,
            list_gamepads,
            list_hotkey_statuses,
            playback_status,
            recording_status,
            emergency_stop_hotkey
        ])
        .build(tauri::generate_context!())
        .expect("error while building Auto Macro Clicker");

    app.run(|app_handle, event| {
        if matches!(event, tauri::RunEvent::ExitRequested { .. }) {
            if let Some(state) = app_handle.try_state::<AppState>() {
                if let Err(error) = state.shutdown() {
                    eprintln!("failed to cleanly stop native input during shutdown: {error}");
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emergency_epoch_rejects_commands_queued_before_or_during_stop() {
        assert!(emergency_command_is_current(0, 0, 0));
        assert!(!emergency_command_is_current(0, 1, 0));
        assert!(!emergency_command_is_current(0, 1, 1));
        assert!(emergency_command_is_current(1, 1, 1));
    }
}
