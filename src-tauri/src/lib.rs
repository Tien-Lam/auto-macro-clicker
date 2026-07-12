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
    emergency_epoch: Arc<AtomicU64>,
}

impl AppState {
    fn new(store: MacroStore, app: AppHandle) -> Self {
        let recorder = Recorder::new();
        let playback = PlaybackRuntime::new();
        let record_play_gate = Arc::new(Mutex::new(()));
        let emergency_epoch = Arc::new(AtomicU64::new(0));
        let (emergency_stop_tx, emergency_stop_rx) = mpsc::channel();
        spawn_emergency_stop_thread(
            app.clone(),
            recorder.clone(),
            playback.clone(),
            record_play_gate.clone(),
            emergency_epoch.clone(),
            emergency_stop_rx,
        );

        Self {
            store,
            recorder,
            playback,
            triggers: TriggerRuntime::new(app, emergency_stop_tx),
            record_play_gate,
            emergency_epoch,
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
    let removed = state.store.delete(&id).map_err(|error| error.to_string())?;
    refresh_triggers(&state)?;
    Ok(removed)
}

#[tauri::command]
fn start_recording(app: AppHandle, state: State<'_, AppState>) -> Result<RecordingStatus, String> {
    let expected_epoch = state.emergency_epoch.load(Ordering::SeqCst);
    let _gate = state.record_play_gate.lock();
    ensure_emergency_epoch_unchanged(expected_epoch, &state.emergency_epoch)?;
    state.triggers.ensure_emergency_stop_available()?;
    if state.playback.status().state != PlaybackState::Idle {
        return Err("stop playback before recording".into());
    }

    state.recorder.start(app)?;
    Ok(RecordingStatus { active: true })
}

#[tauri::command]
fn finish_recording(
    state: State<'_, AppState>,
    mut macro_profile: MacroProfile,
) -> Result<MacroProfile, String> {
    let expected_epoch = state.emergency_epoch.load(Ordering::SeqCst);
    let _gate = state.record_play_gate.lock();
    ensure_emergency_epoch_unchanged(expected_epoch, &state.emergency_epoch)?;

    macro_profile.steps = state.recorder.stop()?;
    ensure_emergency_epoch_unchanged(expected_epoch, &state.emergency_epoch)?;
    save_macro_and_refresh_triggers(&state, macro_profile)
}

#[tauri::command]
fn stop_recording(state: State<'_, AppState>) -> Result<Vec<InputStep>, String> {
    state.recorder.stop()
}

#[tauri::command]
fn discard_recording(state: State<'_, AppState>) -> Result<RecordingStatus, String> {
    state.recorder.discard()?;
    Ok(RecordingStatus { active: false })
}

#[tauri::command]
fn play_macro(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<PlaybackStatus, String> {
    let expected_epoch = state.emergency_epoch.load(Ordering::SeqCst);
    let _gate = state.record_play_gate.lock();
    ensure_emergency_epoch_unchanged(expected_epoch, &state.emergency_epoch)?;
    state.triggers.ensure_emergency_stop_available()?;
    if state.recorder.is_active() {
        return Err("stop or discard the active recording before playback".into());
    }

    let profile = state
        .store
        .get(&id)
        .ok_or_else(|| format!("macro '{id}' was not found"))?;
    state.playback.play(app, profile)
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

fn refresh_triggers(state: &State<'_, AppState>) -> Result<(), String> {
    state.triggers.refresh(&state.store.list())
}

fn save_macro_and_refresh_triggers(
    state: &State<'_, AppState>,
    macro_profile: MacroProfile,
) -> Result<MacroProfile, String> {
    if !macro_profile.has_supported_schema_version() {
        return Err(format!(
            "macro '{}' uses unsupported schema version {}",
            macro_profile.name, macro_profile.schema_version
        ));
    }
    state.triggers.validate_profile(&macro_profile)?;

    let previous_macros = state.store.list();
    let candidate_macros = macro_list_after_save(&previous_macros, macro_profile.clone());
    state.triggers.refresh(&candidate_macros)?;

    match state.store.save(macro_profile) {
        Ok(saved) => Ok(saved),
        Err(error) => {
            let _ = state.triggers.refresh(&previous_macros);
            Err(error.to_string())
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
    emergency_epoch: Arc<AtomicU64>,
    rx: mpsc::Receiver<()>,
) {
    thread::spawn(move || {
        while rx.recv().is_ok() {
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
                    recording_stopped,
                    playback: playback_status,
                },
            );
            emergency_epoch.fetch_add(1, Ordering::SeqCst);
        }
    });
}

fn ensure_emergency_epoch_unchanged(
    expected_epoch: u64,
    emergency_epoch: &AtomicU64,
) -> Result<(), String> {
    let current_epoch = emergency_epoch.load(Ordering::SeqCst);
    if current_epoch == expected_epoch {
        Ok(())
    } else {
        Err("native input command was cancelled by emergency stop".into())
    }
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
        let epoch = AtomicU64::new(0);
        let before_stop = epoch.load(Ordering::SeqCst);

        epoch.fetch_add(1, Ordering::SeqCst);
        assert!(ensure_emergency_epoch_unchanged(before_stop, &epoch).is_err());
        assert!(ensure_emergency_epoch_unchanged(1, &epoch).is_ok());
    }
}
