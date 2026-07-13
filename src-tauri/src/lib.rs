pub mod model;
mod platform;
mod playback;
mod storage;
mod triggers;

use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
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
    EmergencyStopHotkeyStatus, EmergencyStopStatus, GamepadInfo, InputStep, MacroProfile,
    PlaybackState, PlaybackStatus, RecordingStatus, TargetWindow, TriggerSpec,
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
    record_play_gate: Arc<Mutex<()>>,
    emergency_signal_epoch: Arc<AtomicU64>,
    emergency_generation: Arc<AtomicU64>,
    emergency_commit_gate: Arc<Mutex<()>>,
}

impl AppState {
    fn new(store: MacroStore, app: AppHandle) -> Self {
        let recorder = Recorder::new();
        let playback = PlaybackRuntime::new();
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
            record_play_gate,
            emergency_signal_epoch,
            emergency_generation,
            emergency_commit_gate,
        }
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
    let previous_macros = state.store.list();
    let candidate_macros = previous_macros
        .iter()
        .filter(|profile| profile.id != id)
        .cloned()
        .collect::<Vec<_>>();
    state.triggers.refresh(&candidate_macros)?;

    match state.store.delete(&id) {
        Ok(removed) => Ok(removed),
        Err(error) => Err(error_after_trigger_rollback(
            &state,
            &previous_macros,
            error.to_string(),
        )),
    }
}

#[tauri::command]
fn start_recording(
    app: AppHandle,
    state: State<'_, AppState>,
    expected_emergency_generation: u64,
) -> Result<RecordingStatus, String> {
    let _gate = state.record_play_gate.lock();
    ensure_emergency_command_current(expected_emergency_generation, &state)?;
    state.triggers.ensure_emergency_stop_available()?;
    if state.playback.status().state != PlaybackState::Idle {
        return Err("stop playback before recording".into());
    }

    state.recorder.start(app)?;
    if let Err(error) = ensure_emergency_command_current(expected_emergency_generation, &state) {
        let _ = state.recorder.discard_active();
        return Err(error);
    }
    Ok(RecordingStatus { active: true })
}

#[tauri::command]
fn finish_recording(
    state: State<'_, AppState>,
    mut macro_profile: MacroProfile,
    expected_emergency_generation: u64,
) -> Result<MacroProfile, String> {
    let _gate = state.record_play_gate.lock();
    ensure_emergency_command_current(expected_emergency_generation, &state)?;

    let previous_macros = prepare_macro_save(&state, &macro_profile)?;
    macro_profile.steps = match state.recorder.capture_for_finalization() {
        Ok(steps) => steps,
        Err(error) => {
            return Err(error_after_trigger_rollback(
                &state,
                &previous_macros,
                error,
            ));
        }
    };

    let emergency_commit = state.emergency_commit_gate.lock();
    if let Err(error) = ensure_emergency_command_current(expected_emergency_generation, &state) {
        drop(emergency_commit);
        return Err(error_after_trigger_rollback(
            &state,
            &previous_macros,
            error,
        ));
    }
    let save_result = state.store.save(macro_profile);
    drop(emergency_commit);

    match save_result {
        Ok(saved) => {
            state.recorder.complete_finalization();
            Ok(saved)
        }
        Err(error) => Err(error_after_trigger_rollback(
            &state,
            &previous_macros,
            error.to_string(),
        )),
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
    Ok(RecordingStatus { active: false })
}

#[tauri::command]
fn play_macro(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    expected_emergency_generation: u64,
) -> Result<PlaybackStatus, String> {
    let _gate = state.record_play_gate.lock();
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
    id: String,
    trigger: TriggerSpec,
) -> Result<MacroProfile, String> {
    let mut profile = state
        .store
        .get(&id)
        .ok_or_else(|| format!("macro '{id}' was not found"))?;
    profile.trigger = trigger;
    save_macro_and_refresh_triggers(&state, profile)
}

#[tauri::command]
fn unbind_trigger(state: State<'_, AppState>, id: String) -> Result<MacroProfile, String> {
    bind_trigger(state, id, TriggerSpec::Manual)
}

#[tauri::command]
fn list_gamepads(state: State<'_, AppState>) -> Result<Vec<GamepadInfo>, String> {
    Ok(state.triggers.list_gamepads())
}

#[tauri::command]
fn playback_status(state: State<'_, AppState>) -> Result<PlaybackStatus, String> {
    Ok(state.playback.status())
}

#[tauri::command]
fn recording_status(state: State<'_, AppState>) -> Result<RecordingStatus, String> {
    Ok(RecordingStatus {
        active: state.recorder.is_active(),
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
    let previous_macros = prepare_macro_save(state, &macro_profile)?;
    persist_macro_with_trigger_rollback(state, macro_profile, &previous_macros)
}

fn prepare_macro_save(
    state: &State<'_, AppState>,
    macro_profile: &MacroProfile,
) -> Result<Vec<MacroProfile>, String> {
    if !macro_profile.has_supported_schema_version() {
        return Err(format!(
            "macro '{}' uses unsupported schema version {}",
            macro_profile.name, macro_profile.schema_version
        ));
    }
    state.triggers.validate_profile(macro_profile)?;

    let previous_macros = state.store.list();
    let candidate_macros = macro_list_after_save(&previous_macros, macro_profile.clone());
    state.triggers.refresh(&candidate_macros)?;
    Ok(previous_macros)
}

fn persist_macro_with_trigger_rollback(
    state: &State<'_, AppState>,
    macro_profile: MacroProfile,
    previous_macros: &[MacroProfile],
) -> Result<MacroProfile, String> {
    match state.store.save(macro_profile) {
        Ok(saved) => Ok(saved),
        Err(error) => Err(error_after_trigger_rollback(
            state,
            previous_macros,
            error.to_string(),
        )),
    }
}

fn error_after_trigger_rollback(
    state: &State<'_, AppState>,
    previous_macros: &[MacroProfile],
    primary_error: String,
) -> String {
    match state.triggers.refresh(previous_macros) {
        Ok(()) => primary_error,
        Err(rollback_error) => format!(
            "{primary_error}; failed to restore trigger bindings: {rollback_error}. Restart Auto Macro Clicker before using macro triggers"
        ),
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

fn emergency_command_is_current(
    expected_generation: u64,
    signal_epoch: u64,
    committed_generation: u64,
) -> bool {
    signal_epoch == expected_generation && committed_generation == expected_generation
}

pub fn run() {
    tauri::Builder::default()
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
            playback_status,
            recording_status,
            emergency_stop_hotkey
        ])
        .run(tauri::generate_context!())
        .expect("error while running Auto Macro Clicker");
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
