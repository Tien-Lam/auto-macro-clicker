mod bundle;
mod condition_action;
mod detectors;
#[cfg(windows)]
mod emergency_keys;
#[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
mod final_candidate;
mod kept_macros;
mod lifecycle;
mod loops;
#[cfg(any(target_os = "macos", test))]
mod mac_words;
mod macos_playback;
mod macos_recording;
pub mod model;
mod platform;
mod playback;
mod recording_tail;
pub mod run_settings;
mod run_watch;
mod schedules;
pub mod schema_v2;
mod screen_picker;
mod shortcut;
mod storage;
mod text_recognition;
pub mod timestamp;
mod trigger_runs;
mod triggers;
mod variables;
mod visual;
mod visual_capture;
mod visual_match;
use crate::schema_v2::MacroPlatform;

/// Makes the app read text for another copy of itself instead of opening.
#[cfg(windows)]
pub const TEXT_READER_ARGUMENT: &str = "--amc-text-reader";
/// Serves text reading requests on standard input until it closes.
#[cfg(windows)]
pub fn run_text_reader() {
    if text_recognition::serve().is_err() {
        std::process::exit(1);
    }
}

use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc,
    },
    thread,
    time::Duration,
};

#[cfg(feature = "native-test-harness")]
#[doc(hidden)]
pub mod native_test {
    use std::sync::{atomic::AtomicBool, Arc};

    #[cfg(target_os = "macos")]
    use std::{collections::HashSet, sync::atomic::AtomicU64};

    #[cfg(target_os = "macos")]
    use parking_lot::Mutex;

    #[cfg(target_os = "macos")]
    use tauri::AppHandle;

    #[cfg(target_os = "macos")]
    use crate::schema_v2::SchemaV2WindowTarget;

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

    #[cfg(target_os = "macos")]
    pub fn current_macos_display_topology(
    ) -> Result<crate::schema_v2::SchemaV2DisplayTopology, String> {
        crate::platform::current_display_topology_for_native_test()
    }

    /// Opt-in Phase 5 facade. It compiles the real exact-window/native-post
    /// composition only with `native-test-harness`; the shipping backend stays
    /// unavailable. Ordinary CI constructs no facade and posts no input.
    #[cfg(target_os = "macos")]
    pub struct MacosPlaybackHarness {
        core:
            crate::macos_playback::MacosPlaybackCore<crate::macos_playback::NativePlaybackAdapter>,
        environment: Arc<crate::platform::Environment>,
    }

    #[cfg(target_os = "macos")]
    impl MacosPlaybackHarness {
        pub fn new(app: AppHandle) -> Self {
            let environment = Arc::new(crate::platform::Environment::new(
                app,
                Arc::new(AtomicU64::new(0)),
                Arc::new(|_| {}),
                Arc::new(|_| {}),
                Arc::new(|| {}),
            ));
            let adapter = crate::macos_playback::NativePlaybackAdapter::new(environment.clone());
            Self {
                core: crate::macos_playback::MacosPlaybackCore::new(adapter),
                environment,
            }
        }

        pub fn select_target(
            &self,
            discovery_target_id: String,
        ) -> Result<SchemaV2WindowTarget, String> {
            self.environment
                .select_target(discovery_target_id)
                .map(|selection| selection.target)
        }

        pub fn run(
            &self,
            profile: &crate::schema_v2::SchemaV2MacroProfile,
            generation: Arc<AtomicU64>,
            expected_generation: u64,
            cancelled: Arc<AtomicBool>,
            paused: Arc<AtomicBool>,
        ) -> Result<(), String> {
            self.core.execute(
                profile,
                crate::macos_playback::PlaybackControl {
                    pause_epoch: Arc::new(AtomicU64::new(0)),
                    visual_pause: None,
                    show_waiting: Arc::new(|_| {}),
                    expected_generation,
                    generation,
                    cancelled,
                    paused,
                },
            )
        }

        pub fn stop(&self) -> Result<(), String> {
            self.core.cancel_and_wait()
        }

        pub fn shutdown(&self) -> Result<(), String> {
            let mut errors = Vec::new();
            if let Err(error) = self.core.shutdown() {
                errors.push(error);
            }
            if let Err(error) = self.environment.shutdown() {
                errors.push(error);
            }
            if errors.is_empty() {
                Ok(())
            } else {
                Err(errors.join("; "))
            }
        }
    }

    /// Opt-in harness facade for the Phase 4 recorder. It compiles the real
    /// listen-only event-tap adapter without enabling the shipping recorder.
    #[cfg(target_os = "macos")]
    pub struct MacosRecordingHarness {
        recorder: crate::macos_recording::MacosRecorderCore<
            crate::macos_recording::NativeSessionEventTapAdapter,
        >,
        emergency_epoch: Arc<AtomicU64>,
        interruption_receiver: Mutex<Option<std::sync::mpsc::Receiver<String>>>,
    }

    #[cfg(target_os = "macos")]
    impl MacosRecordingHarness {
        pub fn new(
            topology: crate::schema_v2::SchemaV2DisplayTopology,
            own_window_ids: HashSet<u32>,
            app_frontmost: Arc<AtomicBool>,
        ) -> Self {
            let emergency_epoch = Arc::new(AtomicU64::new(0));
            let adapter = crate::macos_recording::NativeSessionEventTapAdapter::new(
                topology,
                std::process::id(),
                Arc::new(own_window_ids),
                app_frontmost,
            );
            Self {
                recorder: crate::macos_recording::MacosRecorderCore::new(
                    adapter,
                    emergency_epoch.clone(),
                    std::process::id(),
                ),
                emergency_epoch,
                interruption_receiver: Mutex::new(None),
            }
        }

        pub fn start(
            &self,
            macro_id: String,
            keyboard_layout_diagnostic: Option<String>,
            emergency_registered: bool,
            input_monitoring_granted: bool,
            secure_input_clear: bool,
            gui_session_active: bool,
        ) -> Result<String, String> {
            let (interruption, interruption_receiver) =
                crate::lifecycle::RecordingInterruptionRuntime::channel();
            *self.interruption_receiver.lock() = Some(interruption_receiver);
            let result = self.recorder.start(
                macro_id,
                keyboard_layout_diagnostic,
                crate::macos_recording::CapturePreflight {
                    emergency_registered,
                    input_monitoring_granted,
                    secure_input_clear,
                    gui_session_active,
                    playback_active: false,
                    emergency_epoch: self
                        .emergency_epoch
                        .load(std::sync::atomic::Ordering::SeqCst),
                },
                interruption,
            );
            if result.is_err() {
                self.interruption_receiver.lock().take();
            }
            result
        }

        pub fn take_interruption(&self) -> Option<String> {
            self.interruption_receiver
                .lock()
                .as_ref()
                .and_then(|receiver| receiver.try_recv().ok())
        }

        pub fn finish(
            &self,
            macro_id: &str,
            session_id: &str,
        ) -> Result<Vec<crate::schema_v2::SchemaV2InputStep>, String> {
            self.recorder.capture_for_finalization(macro_id, session_id)
        }

        pub fn complete_finalization(&self) -> Result<(), String> {
            self.recorder.complete_finalization()
        }

        pub fn discard(&self) -> Result<bool, String> {
            self.recorder.discard()
        }

        pub fn emergency_stop(&self) {
            self.emergency_epoch
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.recorder
                .signal_discontinuity(crate::macos_recording::CaptureDiscontinuity::EmergencyStop);
        }
    }
}

use lifecycle::{RecordingInterruptionRuntime, RecordingPreviewRuntime};
use model::{
    CapabilityRequestAttempts, CapabilityRequestKind, CapabilityStatus, EmergencyStopHotkeyStatus,
    EmergencyStopStatus, GamepadStatus, HotkeyCapabilityState, HotkeyRegistrationStatus,
    InputCleanupState, MacroProfile, PermissionCapabilityState, PlatformCapabilitySnapshot,
    PlatformSafetyStopStatus, PlaybackState, PlaybackStatus, RecordingEdit, RecordingStatus,
    RuntimePlatform, ScheduleStatus, SecureInputState, TargetSelectionFailureKind,
    TargetSelectionOutcome, TargetWindow, TriggerHealthStatus, TriggerSpec, UserSessionState,
};
#[cfg(target_os = "macos")]
use model::{MacosTargetIdentity, MacosTargetPlatform};
use parking_lot::Mutex;
use platform::Recorder;
use playback::PlaybackRuntime;
use schema_v2::{MacroImportInspection, SchemaV2ImportSummary, SchemaV2MacroProfile};
use storage::{
    InactiveSchemaV2MacroSummary, MacroStore, SchemaV2RestoreResult, SchemaV2UpgradeStatus,
};
use tauri::{AppHandle, Emitter, Manager, State};
use trigger_runs::{RunClaim, RunKind};
use triggers::{
    SafetyStopCause, SafetyStopRequest, SafetyStopSignal, TriggerRecoveryBaseline, TriggerRuntime,
    DEFAULT_EMERGENCY_STOP_HOTKEY,
};

#[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
use final_candidate::{FinalCandidateRecordingStatus, FinalCandidateRuntime};

pub struct AppState {
    store: MacroStore,
    visual_store: visual::VisualStore,
    kept: kept_macros::KeptMacros,
    visual_operation: Arc<AtomicBool>,
    recorder: Recorder,
    recording_previews: RecordingPreviewRuntime,
    recording_interruptions: RecordingInterruptionRuntime,
    playback: PlaybackRuntime,
    triggers: TriggerRuntime,
    environment: Arc<platform::Environment>,
    #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
    final_candidate: FinalCandidateRuntime,
    capability_events: CapabilityEventRuntime,
    recording_profile: Arc<Mutex<Option<MacroProfile>>>,
    recording_edit: Arc<Mutex<Option<RecordingEdit>>>,
    recording_trigger_baseline: Arc<Mutex<Option<TriggerRecoveryBaseline>>>,
    /// The stop keys ended the recording, so they are in it.
    recording_ended_by_stop_keys: Arc<AtomicBool>,
    macro_transaction_gate: Arc<Mutex<()>>,
    record_play_gate: Arc<Mutex<()>>,
    emergency_signal_epoch: Arc<AtomicU64>,
    emergency_generation: Arc<AtomicU64>,
    emergency_stop_pending: Arc<AtomicBool>,
    emergency_commit_gate: Arc<Mutex<()>>,
    capability_revision: Arc<AtomicU64>,
    capability_request_attempts: Mutex<CapabilityRequestAttempts>,
    safety_stop: SafetyStopSignal,
    shutting_down: Arc<AtomicBool>,
    /// The renderer has loaded, so it can have changes that are not saved yet.
    renderer_ready: AtomicBool,
}

#[derive(Clone)]
struct RecordingRuntime {
    recorder: Recorder,
    previews: RecordingPreviewRuntime,
    interruptions: RecordingInterruptionRuntime,
    store: MacroStore,
    triggers: TriggerRuntime,
    profile: Arc<Mutex<Option<MacroProfile>>>,
    edit: Arc<Mutex<Option<RecordingEdit>>>,
    trigger_baseline: Arc<Mutex<Option<TriggerRecoveryBaseline>>>,
    ended_by_stop_keys: Arc<AtomicBool>,
    transaction_gate: Arc<Mutex<()>>,
    #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
    final_candidate: FinalCandidateRuntime,
}

struct SafetyStopRuntime {
    playback: PlaybackRuntime,
    record_play_gate: Arc<Mutex<()>>,
    generation: Arc<AtomicU64>,
    pending: Arc<AtomicBool>,
    commit_gate: Arc<Mutex<()>>,
    #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
    final_candidate: FinalCandidateRuntime,
}

enum CapabilityEventCommand {
    Changed,
    Shutdown(mpsc::SyncSender<()>),
}

struct CapabilityEventRuntime {
    tx: mpsc::Sender<CapabilityEventCommand>,
    join: Mutex<Option<thread::JoinHandle<()>>>,
}

impl CapabilityEventRuntime {
    fn new(app: AppHandle) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        let join = thread::Builder::new()
            .name("amc-capability-events".into())
            .spawn(move || capability_event_worker(app, rx))
            .map_err(|error| format!("failed to start capability event worker: {error}"))?;
        Ok(Self {
            tx,
            join: Mutex::new(Some(join)),
        })
    }

    fn changed_handler(&self) -> platform::CapabilityChangedHandler {
        let tx = self.tx.clone();
        Arc::new(move || {
            let _ = tx.send(CapabilityEventCommand::Changed);
        })
    }

    fn shutdown(&self) -> Result<(), String> {
        self.shutdown_with_timeout(Duration::from_secs(2))
    }

    fn shutdown_with_timeout(&self, timeout: Duration) -> Result<(), String> {
        let mut join = self.join.lock();
        let Some(worker) = join.as_ref() else {
            return Ok(());
        };
        if worker.is_finished() {
            return join_capability_event_worker(&mut join);
        }
        let (stopped_tx, stopped_rx) = mpsc::sync_channel(1);
        if let Err(error) = self.tx.send(CapabilityEventCommand::Shutdown(stopped_tx)) {
            if join.as_ref().is_some_and(thread::JoinHandle::is_finished) {
                return join_capability_event_worker(&mut join);
            }
            return Err(format!("failed to stop capability event worker: {error}"));
        }
        match stopped_rx.recv_timeout(timeout) {
            Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                join_capability_event_worker(&mut join)
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if join.as_ref().is_some_and(thread::JoinHandle::is_finished) {
                    join_capability_event_worker(&mut join)
                } else {
                    Err("capability event worker shutdown timed out; retry is required".into())
                }
            }
        }
    }
}

fn join_capability_event_worker(join: &mut Option<thread::JoinHandle<()>>) -> Result<(), String> {
    join.take()
        .expect("worker was present")
        .join()
        .map_err(|_| "capability event worker panicked during shutdown".to_string())
}

fn capability_event_worker(app: AppHandle, rx: mpsc::Receiver<CapabilityEventCommand>) {
    while let Ok(command) = rx.recv() {
        match command {
            CapabilityEventCommand::Changed => {
                if let Some(state) = app.try_state::<AppState>() {
                    let snapshot = state.platform_capability_snapshot();
                    let _ = app.emit("platform-capabilities:changed", snapshot);
                }
            }
            CapabilityEventCommand::Shutdown(stopped) => {
                let _ = stopped.try_send(());
                return;
            }
        }
    }
}

impl AppState {
    fn new(
        store: MacroStore,
        visual_store: visual::VisualStore,
        kept: kept_macros::KeptMacros,
        schedule_pause_marker: PathBuf,
        app: AppHandle,
    ) -> Result<Self, String> {
        let recorder = Recorder::new();
        let recording_previews = RecordingPreviewRuntime::default();
        let recording_interruptions = RecordingInterruptionRuntime::default();
        let playback = PlaybackRuntime::new();
        let macro_transaction_gate = Arc::new(Mutex::new(()));
        let record_play_gate = Arc::new(Mutex::new(()));
        let emergency_signal_epoch = Arc::new(AtomicU64::new(0));
        let emergency_generation = Arc::new(AtomicU64::new(0));
        let emergency_stop_pending = Arc::new(AtomicBool::new(false));
        let emergency_commit_gate = Arc::new(Mutex::new(()));
        let capability_revision = Arc::new(AtomicU64::new(0));
        let recording_profile = Arc::new(Mutex::new(None));
        let recording_edit = Arc::new(Mutex::new(None));
        let recording_trigger_baseline = Arc::new(Mutex::new(None));
        let recording_ended_by_stop_keys = Arc::new(AtomicBool::new(false));
        let capability_events = CapabilityEventRuntime::new(app.clone())?;
        let (safety_stop_tx, safety_stop_rx) = mpsc::channel();
        let safety_stop = SafetyStopSignal::new(
            safety_stop_tx,
            emergency_signal_epoch.clone(),
            emergency_stop_pending.clone(),
        );
        let triggers = TriggerRuntime::new(
            app.clone(),
            safety_stop.clone(),
            emergency_generation.clone(),
            playback.clone(),
            schedule_pause_marker,
        );
        let lifecycle_safety_stop = safety_stop.clone();
        let permission_loss_safety_stop = safety_stop.clone();
        let environment = Arc::new(platform::Environment::new(
            app.clone(),
            capability_revision.clone(),
            Arc::new(move |reason| {
                if lifecycle_safety_stop
                    .signal_platform_transition(reason)
                    .is_err()
                {
                    eprintln!("failed to queue macOS lifecycle safety stop");
                }
            }),
            Arc::new(move |reason| {
                if permission_loss_safety_stop
                    .signal_permission_loss(reason)
                    .is_err()
                {
                    eprintln!("failed to queue macOS permission-loss safety stop");
                }
            }),
            capability_events.changed_handler(),
        ));
        #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
        let final_candidate = FinalCandidateRuntime::new(
            app.clone(),
            environment.clone(),
            emergency_signal_epoch.clone(),
            safety_stop.clone(),
        );
        let recording_runtime = RecordingRuntime {
            recorder: recorder.clone(),
            previews: recording_previews.clone(),
            interruptions: recording_interruptions.clone(),
            store: store.clone(),
            triggers: triggers.clone(),
            profile: recording_profile.clone(),
            edit: recording_edit.clone(),
            trigger_baseline: recording_trigger_baseline.clone(),
            ended_by_stop_keys: recording_ended_by_stop_keys.clone(),
            transaction_gate: macro_transaction_gate.clone(),
            #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
            final_candidate: final_candidate.clone(),
        };
        spawn_safety_stop_thread(
            app.clone(),
            recording_runtime,
            SafetyStopRuntime {
                playback: playback.clone(),
                record_play_gate: record_play_gate.clone(),
                generation: emergency_generation.clone(),
                pending: emergency_stop_pending.clone(),
                commit_gate: emergency_commit_gate.clone(),
                #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
                final_candidate: final_candidate.clone(),
            },
            safety_stop_rx,
        );

        Ok(Self {
            store,
            visual_store,
            kept,
            visual_operation: Arc::new(AtomicBool::new(false)),
            recorder,
            recording_previews,
            recording_interruptions,
            playback: playback.clone(),
            triggers,
            environment,
            #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
            final_candidate,
            capability_events,
            recording_profile,
            recording_edit,
            recording_trigger_baseline,
            recording_ended_by_stop_keys,
            macro_transaction_gate,
            record_play_gate,
            emergency_signal_epoch,
            emergency_generation,
            emergency_stop_pending,
            emergency_commit_gate,
            capability_revision,
            capability_request_attempts: Mutex::new(CapabilityRequestAttempts::default()),
            safety_stop,
            shutting_down: Arc::new(AtomicBool::new(false)),
            renderer_ready: AtomicBool::new(false),
        })
    }

    fn platform_capability_snapshot(&self) -> PlatformCapabilitySnapshot {
        let emergency = self.triggers.emergency_stop_hotkey_status();
        let environment = platform::environment_capabilities(
            &self.environment,
            self.capability_revision.load(Ordering::SeqCst),
        );
        let shared_cleanup_verified = self.playback.cleanup_is_verified();
        #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
        let cleanup_verified =
            shared_cleanup_verified && self.final_candidate.cleanup_is_verified();
        #[cfg(not(all(target_os = "macos", feature = "macos-final-candidate")))]
        let cleanup_verified = shared_cleanup_verified;
        let input_cleanup = if cleanup_verified {
            CapabilityStatus::new(InputCleanupState::Verified, None)
        } else {
            CapabilityStatus::new(
                InputCleanupState::Unverified,
                Some(
                    "Playback cleanup is pending or a synthetic release could not be verified; retry cleanup before native work"
                        .into(),
                ),
            )
        };
        let hotkeys = if emergency.registered {
            CapabilityStatus::new(HotkeyCapabilityState::Available, None)
        } else if let Some(error) = emergency.error {
            CapabilityStatus::new(HotkeyCapabilityState::Error, Some(error))
        } else {
            CapabilityStatus::new(
                HotkeyCapabilityState::Unavailable,
                Some("the emergency stop hotkey is unavailable".into()),
            )
        };

        PlatformCapabilitySnapshot {
            revision: environment.revision,
            platform: current_runtime_platform(),
            recording: environment.recording,
            input_posting: environment.input_posting,
            target_control: environment.target_control,
            hotkeys,
            secure_input: environment.secure_input,
            user_session: environment.user_session,
            input_cleanup,
            request_attempts: self.capability_request_attempts.lock().clone(),
        }
    }

    fn shutdown(&self) -> Result<(), String> {
        self.shutting_down.store(true, Ordering::SeqCst);
        // The new generation ends a run at once. Announce the shutdown first, so that
        // the run does not wait for this thread to release its held input.
        #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
        self.final_candidate.begin_shutdown();
        advance_shutdown_safety_generation(
            &self.emergency_signal_epoch,
            &self.emergency_generation,
            &self.emergency_stop_pending,
            &self.emergency_commit_gate,
        );

        let _gate = self.record_play_gate.lock();
        let playback_result = self.playback.cancel_and_wait();
        #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
        let final_candidate_result = self.final_candidate.shutdown();
        let recorder_result = platform::shutdown_recorder(&self.recorder);
        let preview_result = self.recording_previews.stop_and_wait();
        let interruption_result = self.recording_interruptions.stop_and_wait();
        let hotkey_result = self.triggers.shutdown();
        let environment_result = self.environment.shutdown();
        let capability_event_result = self.capability_events.shutdown();
        *self.recording_profile.lock() = None;
        *self.recording_edit.lock() = None;
        *self.recording_trigger_baseline.lock() = None;
        let shared_result = combine_cleanup_results([
            environment_result,
            playback_result,
            recorder_result,
            preview_result,
            interruption_result,
            hotkey_result,
            capability_event_result,
        ]);
        #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
        {
            combine_cleanup_results([shared_result, final_candidate_result])
        }
        #[cfg(not(all(target_os = "macos", feature = "macos-final-candidate")))]
        {
            shared_result
        }
    }
}

const fn current_runtime_platform() -> RuntimePlatform {
    #[cfg(target_os = "windows")]
    {
        RuntimePlatform::Windows
    }
    #[cfg(target_os = "macos")]
    {
        RuntimePlatform::Macos
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        RuntimePlatform::Unsupported
    }
}

#[tauri::command]
fn list_macros(state: State<'_, AppState>) -> Result<Vec<MacroProfile>, String> {
    Ok(state.store.list())
}

#[cfg(any(target_os = "macos", test))]
fn classify_target_selection_failure(error: &str) -> TargetSelectionFailureKind {
    let normalized = error.to_ascii_lowercase();
    if normalized.contains("secure input") || normalized.contains("protected") {
        TargetSelectionFailureKind::ProtectedDestination
    } else if normalized.contains("ambiguous")
        || normalized.contains("more than one")
        || normalized.contains("multiple")
    {
        TargetSelectionFailureKind::AmbiguousTarget
    } else if normalized.contains("stale")
        || normalized.contains("changed")
        || normalized.contains("transition")
        || normalized.contains("replaced")
    {
        TargetSelectionFailureKind::StaleTarget
    } else if normalized.contains("no longer")
        || normalized.contains("no complete")
        || normalized.contains("not found")
        || normalized.contains("no matching")
        || normalized.contains("closed")
    {
        TargetSelectionFailureKind::MissingTarget
    } else if normalized.contains("focus")
        || normalized.contains("frontmost")
        || normalized.contains("activation")
    {
        TargetSelectionFailureKind::FocusRefused
    } else if normalized.contains("permission") || normalized.contains("accessibility") {
        TargetSelectionFailureKind::PermissionLost
    } else {
        TargetSelectionFailureKind::BackendError
    }
}

#[cfg(any(target_os = "macos", test))]
fn valid_macos_discovery_target_id(value: &str) -> bool {
    value.strip_prefix("macos-target:").is_some_and(|opaque| {
        opaque.len() == 64 && opaque.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

#[cfg(target_os = "macos")]
#[tauri::command]
fn select_macos_target(
    state: State<'_, AppState>,
    discovery_target_id: String,
) -> Result<TargetSelectionOutcome, String> {
    if !valid_macos_discovery_target_id(&discovery_target_id) {
        return Ok(TargetSelectionOutcome::Rejected {
            reason: TargetSelectionFailureKind::BackendError,
            detail: "macOS target selection ID is invalid; refresh targets and choose again".into(),
        });
    }
    match platform::select_macos_target(&state.environment, discovery_target_id.clone()) {
        Ok((label, target)) => match MacosTargetIdentity::try_from(target) {
            Ok(target) => Ok(TargetSelectionOutcome::Selected {
                platform: MacosTargetPlatform::Macos,
                selection_id: discovery_target_id,
                label,
                target,
            }),
            Err(detail) => Ok(TargetSelectionOutcome::Rejected {
                reason: TargetSelectionFailureKind::BackendError,
                detail,
            }),
        },
        Err(detail) => Ok(TargetSelectionOutcome::Rejected {
            reason: classify_target_selection_failure(&detail),
            detail: mac_words::window_error(detail),
        }),
    }
}

#[cfg(not(target_os = "macos"))]
#[tauri::command]
fn select_macos_target(
    _state: State<'_, AppState>,
    _discovery_target_id: String,
) -> Result<TargetSelectionOutcome, String> {
    Ok(TargetSelectionOutcome::Rejected {
        reason: TargetSelectionFailureKind::Unsupported,
        detail: "macOS target selection is unavailable on this operating system".into(),
    })
}

#[tauri::command]
fn final_candidate_gate_state() -> serde_json::Value {
    #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
    {
        serde_json::to_value(final_candidate::FinalCandidateGateState::enabled())
            .expect("Final Phase candidate gate state is serializable")
    }
    #[cfg(not(all(target_os = "macos", feature = "macos-final-candidate")))]
    {
        serde_json::json!({
            "enabled": false,
            "gate": "disabled",
            "nativeRecording": false,
            "selectedWindowPlayback": false,
            "globalPlayback": false,
            "storageActivation": false
        })
    }
}

/// Read-only build identity probe used before any GUI or native input runtime starts.
pub fn build_identity_json() -> String {
    serde_json::json!({
        "kind": "autoMacroClickerBuildIdentity",
        "sourceCommit": env!("AMC_BUILD_GIT_COMMIT"),
        "capabilityGate": final_candidate_gate_state(),
    })
    .to_string()
}

#[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
#[tauri::command]
fn final_candidate_play_macos_profile(
    state: State<'_, AppState>,
    macro_profile: SchemaV2MacroProfile,
    expected_emergency_generation: u64,
) -> Result<PlaybackStatus, String> {
    let _gate = state.record_play_gate.lock();
    let _transaction = state.macro_transaction_gate.lock();
    ensure_app_running(&state)?;
    ensure_no_visual_operation(&state)?;
    ensure_emergency_command_current(expected_emergency_generation, &state)?;
    state.triggers.ensure_emergency_stop_available()?;
    ensure_playback_capabilities(&state.platform_capability_snapshot())?;
    ensure_recording_allows_action(platform::recorder_is_active(&state.recorder), "playback")?;
    if state.playback.status().state != PlaybackState::Idle {
        return Err("stop shared playback before Final Phase candidate playback".into());
    }
    let plan = state.visual_store.get(visual::MacroKey {
        platform: macro_profile.platform,
        macro_id: macro_profile.id.clone(),
    })?;
    let visual = visual::VisualExecution {
        plan,
        capture: visual_capture::Capture {
            environment: state.environment.clone(),
            target: visual::CaptureTarget::Macos {
                target: macro_profile.target.clone(),
            },
            target_focus: visual_capture::TargetFocus::Require,
        },
    };
    state.final_candidate.play(
        macro_profile,
        state.emergency_signal_epoch.clone(),
        expected_emergency_generation,
        visual,
    )
}

#[cfg(not(all(target_os = "macos", feature = "macos-final-candidate")))]
#[tauri::command]
fn final_candidate_play_macos_profile(
    _state: State<'_, AppState>,
    _macro_profile: SchemaV2MacroProfile,
    _expected_emergency_generation: u64,
) -> Result<PlaybackStatus, String> {
    Err("Final Phase candidate native paths are disabled in this build".into())
}

#[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
#[tauri::command]
fn final_candidate_start_macos_recording(
    state: State<'_, AppState>,
    macro_profile: SchemaV2MacroProfile,
    expected_emergency_generation: u64,
) -> Result<FinalCandidateRecordingStatus, String> {
    let _gate = state.record_play_gate.lock();
    let _transaction = state.macro_transaction_gate.lock();
    ensure_app_running(&state)?;
    ensure_no_visual_operation(&state)?;
    ensure_emergency_command_current(expected_emergency_generation, &state)?;
    state.triggers.ensure_emergency_stop_available()?;
    ensure_recording_capabilities(&state.platform_capability_snapshot())?;
    ensure_recording_inactive(
        platform::recorder_is_active(&state.recorder),
        state.recording_profile.lock().is_some(),
    )?;
    if state.playback.status().state != PlaybackState::Idle {
        return Err("stop shared playback before Final Phase candidate recording".into());
    }
    let capabilities = state.platform_capability_snapshot();
    let emergency_registered = state.triggers.emergency_stop_hotkey_status().registered;
    let started = state.final_candidate.start_recording(
        macro_profile,
        &capabilities,
        emergency_registered,
    )?;
    if let Err(error) = ensure_emergency_command_current(expected_emergency_generation, &state) {
        return match state.final_candidate.discard_recording() {
            Ok(_) => Err(error),
            Err(cleanup) => Err(format!(
                "{error}; stale Final Phase candidate recording cleanup failed: {cleanup}"
            )),
        };
    }
    Ok(started)
}

#[cfg(not(all(target_os = "macos", feature = "macos-final-candidate")))]
#[tauri::command]
fn final_candidate_start_macos_recording(
    _state: State<'_, AppState>,
    _macro_profile: SchemaV2MacroProfile,
    _expected_emergency_generation: u64,
) -> Result<serde_json::Value, String> {
    Err("Final Phase candidate native paths are disabled in this build".into())
}

#[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
#[tauri::command]
fn final_candidate_finish_macos_recording(
    state: State<'_, AppState>,
    expected_emergency_generation: u64,
    expected_recording_session_id: String,
) -> Result<FinalCandidateRecordingStatus, String> {
    let _gate = state.record_play_gate.lock();
    let _transaction = state.macro_transaction_gate.lock();
    ensure_app_running(&state)?;
    ensure_emergency_command_current(expected_emergency_generation, &state)?;
    let finished = state
        .final_candidate
        .finish_recording(&expected_recording_session_id)?;
    if let Err(error) = ensure_emergency_command_current(expected_emergency_generation, &state) {
        return match state.final_candidate.discard_recording() {
            Ok(_) => Err(error),
            Err(cleanup) => Err(format!(
                "{error}; stale Final Phase candidate finalization cleanup failed: {cleanup}"
            )),
        };
    }
    Ok(finished)
}

#[cfg(not(all(target_os = "macos", feature = "macos-final-candidate")))]
#[tauri::command]
fn final_candidate_finish_macos_recording(
    _state: State<'_, AppState>,
    _expected_emergency_generation: u64,
    _expected_recording_session_id: String,
) -> Result<serde_json::Value, String> {
    Err("Final Phase candidate native paths are disabled in this build".into())
}

#[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
#[tauri::command]
fn final_candidate_discard_macos_recording(
    state: State<'_, AppState>,
) -> Result<FinalCandidateRecordingStatus, String> {
    let _gate = state.record_play_gate.lock();
    let _transaction = state.macro_transaction_gate.lock();
    state.final_candidate.discard_recording()
}

#[cfg(not(all(target_os = "macos", feature = "macos-final-candidate")))]
#[tauri::command]
fn final_candidate_discard_macos_recording(
    _state: State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    Err("Final Phase candidate native paths are disabled in this build".into())
}

#[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
#[tauri::command]
fn final_candidate_macos_recording_status(
    state: State<'_, AppState>,
) -> Result<FinalCandidateRecordingStatus, String> {
    state.final_candidate.recording_status()
}

#[cfg(not(all(target_os = "macos", feature = "macos-final-candidate")))]
#[tauri::command]
fn final_candidate_macos_recording_status(
    _state: State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    Err("Final Phase candidate native paths are disabled in this build".into())
}

/// Where the pointer is now, with the screens as they are arranged now.
#[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
#[tauri::command]
fn final_candidate_macos_pointer_position(
    state: State<'_, AppState>,
) -> Result<schema_v2::SchemaV2PointerPosition, String> {
    let (x, y) = state.environment.current_playback_cursor()?;
    schema_v2::SchemaV2PointerPosition::macos_quartz_global(
        x,
        y,
        state.environment.current_playback_topology()?,
    )
}

#[cfg(not(all(target_os = "macos", feature = "macos-final-candidate")))]
#[tauri::command]
fn final_candidate_macos_pointer_position(
    _state: State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    Err("Final Phase candidate native paths are disabled in this build".into())
}

#[tauri::command]
fn export_stored_macros(state: State<'_, AppState>) -> Result<String, String> {
    let _transaction = state.macro_transaction_gate.lock();
    state.store.export_json().map_err(|error| error.to_string())
}

#[tauri::command]
fn export_macro_bundle(
    state: State<'_, AppState>,
    selections: Vec<bundle::Selection>,
) -> Result<String, String> {
    let _admission = state.record_play_gate.lock();
    let _transaction = state.macro_transaction_gate.lock();
    ensure_visual_idle(&state)?;
    bundle::export(&state.store, &state.visual_store, selections).map_err(|e| e.to_string())
}

#[tauri::command]
fn preview_macro_bundle(
    state: State<'_, AppState>,
    raw: String,
) -> Result<bundle::Preview, String> {
    let _transaction = state.macro_transaction_gate.lock();
    bundle::preview(&state.store, &raw).map_err(|e| e.to_string())
}

#[tauri::command]
fn import_macro_bundle(
    state: State<'_, AppState>,
    raw: String,
    selected_entry_ids: Vec<String>,
    expected_digest: String,
    expected_emergency_generation: u64,
) -> Result<bundle::ImportResult, String> {
    let _admission = state.record_play_gate.lock();
    let _transaction = state.macro_transaction_gate.lock();
    ensure_visual_idle(&state)?;
    let _commit = state.emergency_commit_gate.lock();
    ensure_emergency_command_current(expected_emergency_generation, &state)?;
    bundle::import_guarded(
        &state.store,
        &state.visual_store,
        &raw,
        selected_entry_ids,
        &expected_digest,
        || {
            ensure_app_running(&state).map_err(anyhow::Error::msg)?;
            ensure_emergency_command_current(expected_emergency_generation, &state)
                .map_err(anyhow::Error::msg)
        },
    )
    .map_err(|e| e.to_string())
}

#[tauri::command]
fn list_inactive_schema_v2(
    state: State<'_, AppState>,
) -> Result<Vec<InactiveSchemaV2MacroSummary>, String> {
    Ok(state.store.list_inactive_schema_v2())
}

#[tauri::command]
fn list_inactive_schema_v1(
    state: State<'_, AppState>,
) -> Result<Vec<storage::InactiveSchemaV1MacroSummary>, String> {
    let _transaction = state.macro_transaction_gate.lock();
    Ok(state.store.list_inactive_schema_v1())
}

#[tauri::command]
fn inspect_inactive_schema_v1(
    state: State<'_, AppState>,
    storage_key: String,
) -> Result<MacroProfile, String> {
    let _transaction = state.macro_transaction_gate.lock();
    state
        .store
        .inspect_inactive_schema_v1(&storage_key)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn export_inactive_schema_v1(
    state: State<'_, AppState>,
    storage_key: String,
) -> Result<String, String> {
    let _transaction = state.macro_transaction_gate.lock();
    state
        .store
        .export_inactive_schema_v1(&storage_key)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn export_inactive_schema_v2(
    state: State<'_, AppState>,
    storage_key: String,
) -> Result<String, String> {
    state
        .store
        .export_inactive_schema_v2(&storage_key)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn inspect_inactive_schema_v2(
    state: State<'_, AppState>,
    storage_key: String,
) -> Result<SchemaV2MacroProfile, String> {
    state
        .store
        .inspect_inactive_schema_v2(&storage_key)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn import_schema_v2(
    state: State<'_, AppState>,
    raw: String,
) -> Result<SchemaV2ImportSummary, String> {
    let _record_play = state.record_play_gate.lock();
    let _transaction = state.macro_transaction_gate.lock();
    ensure_recording_allows_action(
        platform::recorder_is_active(&state.recorder),
        "importing a macro",
    )?;
    if state.playback.status().state != PlaybackState::Idle {
        return Err("stop playback before importing a macro".into());
    }
    state
        .store
        .import_schema_v2(&raw)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn save_macos_macro(
    state: State<'_, AppState>,
    storage_key: String,
    macro_profile: SchemaV2MacroProfile,
) -> Result<storage::SavedMacosMacro, String> {
    let _record_play = state.record_play_gate.lock();
    let _transaction = state.macro_transaction_gate.lock();
    ensure_macos_macros_idle(&state)?;
    let saved = state
        .store
        .save_macos_macro(&storage_key, macro_profile)
        .map_err(|error| error.to_string())?;
    #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
    state
        .final_candidate
        .forget_finished_recording(&saved.profile.id);
    Ok(saved)
}

#[tauri::command]
fn delete_macos_macro(
    state: State<'_, AppState>,
    storage_key: String,
) -> Result<DeleteMacroResult, String> {
    let _record_play = state.record_play_gate.lock();
    let _transaction = state.macro_transaction_gate.lock();
    ensure_macos_macros_idle(&state)?;
    let profile = state
        .store
        .inspect_inactive_schema_v2(&storage_key)
        .map_err(|error| error.to_string())?;
    if !profile.steps.is_empty() {
        let conditions = state.visual_store.get(visual::MacroKey {
            platform: MacroPlatform::Macos,
            macro_id: profile.id.clone(),
        })?;
        let profile_json = state
            .store
            .export_inactive_schema_v2(&storage_key)
            .map_err(|error| error.to_string())?;
        state
            .kept
            .keep_removed_macos(
                profile.name.clone(),
                profile.steps.len(),
                profile_json,
                conditions,
            )
            .map_err(|error| {
                format!("the macro was not deleted, because no copy could be kept: {error}")
            })?;
    }
    let id = state
        .store
        .delete_macos_macro(&storage_key)
        .map_err(|error| error.to_string())?;
    #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
    state.final_candidate.forget_finished_recording(&id);
    let key = visual::MacroKey {
        platform: schema_v2::MacroPlatform::Macos,
        macro_id: id,
    };
    let warning = state.visual_store.remove(key).err().map(|error| {
        format!("The macro was deleted, but its visual conditions could not be removed: {error}")
    });
    Ok(DeleteMacroResult {
        removed: true,
        warning,
    })
}

fn ensure_macos_macros_idle(state: &AppState) -> Result<(), String> {
    ensure_no_visual_operation(state)?;
    ensure_recording_allows_action(
        platform::recorder_is_active(&state.recorder),
        "changing macros",
    )?;
    if state.playback.status().state != PlaybackState::Idle {
        return Err("stop playback before changing macros".into());
    }
    #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
    if state.final_candidate.recording_is_owned() || !state.final_candidate.playback_is_idle() {
        return Err("stop recording and playback before changing macros".into());
    }
    Ok(())
}

#[tauri::command]
fn inspect_macro_import(raw: String) -> Result<MacroImportInspection, String> {
    schema_v2::inspect_macro_import(&raw)
}

#[tauri::command]
fn split_macro_import(
    state: State<'_, AppState>,
    raw: String,
) -> Result<Vec<schema_v2::MacroImportEntry>, String> {
    let mut entries = schema_v2::split_macro_import(&raw)?;
    for entry in &mut entries {
        entry.unreadable |= state.store.is_unreadable_v1_entry(&entry.raw);
    }
    Ok(entries)
}

#[tauri::command]
fn schema_v2_upgrade_status(state: State<'_, AppState>) -> Result<SchemaV2UpgradeStatus, String> {
    Ok(state.store.schema_v2_upgrade_status())
}

#[tauri::command]
fn restore_pre_v2_backup(state: State<'_, AppState>) -> Result<SchemaV2RestoreResult, String> {
    let _record_play = state.record_play_gate.lock();
    let _transaction = state.macro_transaction_gate.lock();
    ensure_recording_allows_action(
        platform::recorder_is_active(&state.recorder),
        "restoring macro storage",
    )?;
    if state.playback.status().state != PlaybackState::Idle {
        return Err("stop playback before restoring the pre-v2 backup".into());
    }

    // Restoring replaces every macro, so keep the ones that are there now.
    for profile in state.store.list() {
        if profile.steps.is_empty() {
            continue;
        }
        let conditions = windows_conditions(&state, &profile.id)?;
        state
            .kept
            .keep_removed(kept_macros::RemovedKind::Macro, profile, conditions)
            .map_err(|error| {
                format!(
                    "the backup was not restored, because your macros could not be kept: {error}"
                )
            })?;
    }
    let mut result = state
        .store
        .restore_pre_v2_backup()
        .map_err(|error| error.to_string())?;
    if let Err(error) = state.triggers.refresh(&state.store.list()) {
        let warning = format!(
            "the store was restored, but macro triggers remain disabled until they can be refreshed: {error}"
        );
        result.trigger_warning = Some(warning.clone());
        result.message = format!("{} {warning}", result.message);
    }
    Ok(result)
}

#[tauri::command]
fn save_macro(
    state: State<'_, AppState>,
    macro_profile: MacroProfile,
) -> Result<MacroProfile, String> {
    save_macro_and_refresh_triggers(&state, macro_profile)
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct DeleteMacroResult {
    removed: bool,
    warning: Option<String>,
}

#[tauri::command]
fn delete_macro(state: State<'_, AppState>, id: String) -> Result<DeleteMacroResult, String> {
    let _transaction = state.macro_transaction_gate.lock();
    if platform::recorder_is_active(&state.recorder) {
        return Err("stop or discard the active recording before changing macros".into());
    }
    if state.playback.status().macro_id.as_deref() == Some(id.as_str()) {
        return Err("this macro is running; stop it before you delete it".into());
    }
    if let Some(profile) = state.store.get(&id).filter(|item| !item.steps.is_empty()) {
        let conditions = windows_conditions(&state, &id)?;
        state
            .kept
            .keep_removed(kept_macros::RemovedKind::Macro, profile, conditions)
            .map_err(|error| {
                format!("the macro was not deleted, because no copy could be kept: {error}")
            })?;
    }
    let removed = state.store.delete(&id).map_err(|error| error.to_string())?;
    let mut warning = None;
    if removed {
        let _ = state.triggers.refresh(&state.store.list());
        // Restoring the backup brings macros back with their triggers, so a
        // macro in it must not lose the conditions that guard it.
        if !state.store.pre_v2_backup_may_contain(&id) {
            let key = visual::MacroKey {
                platform: schema_v2::MacroPlatform::Windows,
                macro_id: id,
            };
            warning = state.visual_store.remove(key).err().map(|error| {
                format!(
                    "The macro was deleted, but its visual conditions could not be removed: {error}"
                )
            });
        }
    }
    Ok(DeleteMacroResult { removed, warning })
}

fn windows_key(macro_id: &str) -> visual::MacroKey {
    visual::MacroKey {
        platform: MacroPlatform::Windows,
        macro_id: macro_id.to_string(),
    }
}

/// Fails when the conditions cannot be read, so that they are never lost.
fn windows_conditions(state: &AppState, macro_id: &str) -> Result<visual::Plan, String> {
    state.visual_store.get(windows_key(macro_id))
}

/// Saves steps and their conditions as one change. Playback takes the same
/// lock, so no run can start with the one but without the other.
#[tauri::command]
fn save_macro_with_conditions(
    state: State<'_, AppState>,
    macro_profile: MacroProfile,
    plan: visual::Plan,
) -> Result<MacroProfile, String> {
    let _gate = state.record_play_gate.lock();
    let _transaction = state.macro_transaction_gate.lock();
    // After a shutdown nothing can start or use the screen any more, and the last
    // changes are saved then.
    if !state.shutting_down.load(Ordering::SeqCst) {
        ensure_visual_idle(&state)?;
    }
    save_with_conditions_locked(&state, macro_profile, plan)
}

fn save_with_conditions_locked(
    state: &State<'_, AppState>,
    macro_profile: MacroProfile,
    plan: visual::Plan,
) -> Result<MacroProfile, String> {
    if plan.key != windows_key(&macro_profile.id) {
        return Err("the conditions belong to another macro".into());
    }
    let before = windows_conditions(state, &macro_profile.id)?;
    state.visual_store.save(plan)?;
    save_macro_and_refresh_triggers_locked(state, macro_profile).map_err(|error| {
        match state.visual_store.save(before) {
            Ok(()) => error,
            Err(undo) => format!("{error}; the earlier conditions could not be put back: {undo}"),
        }
    })
}

#[tauri::command]
fn list_removed_macros(
    state: State<'_, AppState>,
) -> Result<Vec<kept_macros::RemovedSummary>, String> {
    state.kept.removed()
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct RestoredMacro {
    platform: MacroPlatform,
    id: String,
    /// The shortcut, button or schedule belongs to another macro by now.
    trigger_removed: bool,
}

#[tauri::command]
fn restore_removed_macro(state: State<'_, AppState>, id: String) -> Result<RestoredMacro, String> {
    let _gate = state.record_play_gate.lock();
    let _transaction = state.macro_transaction_gate.lock();
    ensure_visual_idle(&state)?;
    let restored = match state.kept.find_removed(&id)? {
        kept_macros::Restored::Windows(profile, conditions) => {
            let mut profile = *profile;
            let mut conditions =
                conditions.map_or_else(|| visual::Plan::empty(windows_key("")), |plan| *plan);
            if state.store.get(&profile.id).is_some() {
                profile.id = uuid::Uuid::new_v4().to_string();
            }
            conditions.key = windows_key(&profile.id);
            let trigger_removed = state
                .store
                .list()
                .iter()
                .any(|other| same_trigger(&other.trigger, &profile.trigger));
            if trigger_removed {
                profile.trigger = TriggerSpec::Manual;
            }
            let saved = save_with_conditions_locked(&state, profile, conditions)?;
            RestoredMacro {
                platform: MacroPlatform::Windows,
                id: saved.id,
                trigger_removed,
            }
        }
        kept_macros::Restored::Macos(profile_json, conditions) => {
            let imported = state
                .store
                .import_schema_v2(&profile_json)
                .map_err(|error| error.to_string())?;
            if let Some(mut conditions) = conditions {
                conditions.key = visual::MacroKey {
                    platform: MacroPlatform::Macos,
                    macro_id: imported.id.clone(),
                };
                state.visual_store.save(*conditions)?;
            }
            RestoredMacro {
                platform: MacroPlatform::Macos,
                id: imported.id,
                trigger_removed: false,
            }
        }
    };
    // Only a copy is left behind if this fails.
    let _ = state.kept.forget_removed(&id);
    Ok(restored)
}

/// Whether two macros would answer to the same shortcut or gamepad button.
fn same_trigger(left: &TriggerSpec, right: &TriggerSpec) -> bool {
    match (left, right) {
        (TriggerSpec::Hotkey { combo: left, .. }, TriggerSpec::Hotkey { combo, .. }) => {
            left.eq_ignore_ascii_case(combo)
        }
        (
            TriggerSpec::GamepadButton { button: left, .. },
            TriggerSpec::GamepadButton { button, .. },
        ) => left.eq_ignore_ascii_case(button),
        _ => false,
    }
}

#[tauri::command]
fn list_macro_versions(
    state: State<'_, AppState>,
    macro_id: String,
) -> Result<Vec<kept_macros::VersionSummary>, String> {
    state.kept.versions(&macro_id)
}

/// Brings earlier steps back. The current ones become another version first.
#[tauri::command]
fn restore_macro_version(
    state: State<'_, AppState>,
    macro_id: String,
    version_id: String,
) -> Result<MacroProfile, String> {
    let _gate = state.record_play_gate.lock();
    let _transaction = state.macro_transaction_gate.lock();
    ensure_visual_idle(&state)?;
    let mut profile = state
        .store
        .get(&macro_id)
        .ok_or_else(|| format!("macro '{macro_id}' was not found"))?;
    let version = state.kept.find_version(&macro_id, &version_id)?;
    keep_version(&state, &profile)?;
    profile.steps = version.steps;
    let conditions = version
        .conditions
        .map_or_else(|| visual::Plan::empty(windows_key(&macro_id)), |plan| *plan);
    save_with_conditions_locked(&state, profile, conditions)
}

fn drop_conditions_of_removed_steps(state: &AppState, saved: &MacroProfile) -> Result<(), String> {
    let mut plan = windows_conditions(state, &saved.id)?;
    let before = plan.rules.len();
    plan.rules.retain(|rule| {
        saved
            .steps
            .iter()
            .any(|step| step.id() == rule.before_step_id)
    });
    if plan.rules.len() == before {
        return Ok(());
    }
    state.visual_store.save(plan)
}

fn keep_version(state: &AppState, profile: &MacroProfile) -> Result<(), String> {
    if profile.steps.is_empty() {
        return Ok(());
    }
    let conditions = windows_conditions(state, &profile.id)?;
    state
        .kept
        .keep_version(&profile.id, profile.steps.clone(), conditions)
}

#[tauri::command]
fn start_recording(
    app: AppHandle,
    state: State<'_, AppState>,
    macro_profile: MacroProfile,
    expected_emergency_generation: u64,
    recording_edit: Option<RecordingEdit>,
) -> Result<RecordingStatus, String> {
    let _gate = state.record_play_gate.lock();
    let _transaction = state.macro_transaction_gate.lock();
    ensure_app_running(&state)?;
    ensure_no_visual_operation(&state)?;
    ensure_emergency_command_current(expected_emergency_generation, &state)?;
    state.triggers.ensure_emergency_stop_available()?;
    ensure_recording_capabilities(&state.platform_capability_snapshot())?;
    #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
    if state.final_candidate.recording_is_owned() {
        return Err("discard or finish Final Phase candidate recording before recording".into());
    }
    if state.playback.status().state != PlaybackState::Idle {
        return Err("stop playback before recording".into());
    }
    #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
    if !state.final_candidate.playback_is_idle() {
        return Err("stop Final Phase candidate playback before recording".into());
    }
    ensure_recording_inactive(
        platform::recorder_is_active(&state.recorder),
        state.recording_profile.lock().is_some(),
    )?;
    state.recording_previews.stop_and_wait().map_err(|error| {
        format!("stale recording preview cleanup failed; retry recording: {error}")
    })?;
    state
        .recording_interruptions
        .stop_and_wait()
        .map_err(|error| {
            format!("stale recording interruption cleanup failed; retry recording: {error}")
        })?;
    if state.store.get(&macro_profile.id).is_none() {
        return Err(format!("macro '{}' was not found", macro_profile.id));
    }
    validate_macro_profile(&state, &macro_profile)?;
    let recording_edit = recording_edit.unwrap_or(RecordingEdit::ReplaceAll);
    validate_recording_edit(&recording_edit, &macro_profile.steps)?;
    let previous_macros = state.store.list();
    let trigger_baseline = state.triggers.recovery_baseline();
    let candidate_macros = macro_list_after_save(&previous_macros, macro_profile.clone());
    if let Err(error) = state.triggers.preflight(&candidate_macros) {
        return Err(restore_trigger_snapshot_after_recording_error(
            &state,
            &previous_macros,
            &trigger_baseline,
            format!("recording trigger preflight failed: {error}"),
        ));
    }

    let (preview_ingress, preview_receiver) = RecordingPreviewRuntime::channel();
    let (interruption_ingress, interruption_receiver) = RecordingInterruptionRuntime::channel();
    let recording_session_id = match platform::start_recorder(
        &state.recorder,
        macro_profile.id.clone(),
        preview_ingress,
        interruption_ingress,
    ) {
        Ok(session_id) => session_id,
        Err(error) => {
            return Err(restore_trigger_snapshot_after_recording_error(
                &state,
                &previous_macros,
                &trigger_baseline,
                error,
            ))
        }
    };
    if let Err(error) =
        state
            .recording_previews
            .start(app.clone(), recording_session_id.clone(), preview_receiver)
    {
        if let Err(cleanup) = platform::discard_recording(&state.recorder) {
            *state.recording_profile.lock() = Some(macro_profile.clone());
            *state.recording_edit.lock() = Some(recording_edit.clone());
            *state.recording_trigger_baseline.lock() = Some(trigger_baseline);
            let error = format!(
                "{error}; recording cleanup failed and the active capture must be discarded: {cleanup}"
            );
            let _ = app.emit("error", error);
            return Ok(RecordingStatus {
                active: true,
                macro_id: Some(macro_profile.id.clone()),
                session_id: Some(recording_session_id),
                macro_profile: Some(macro_profile),
                edit: Some(recording_edit),
                steps: Vec::new(),
                interrupted_reason: None,
            });
        }
        let preview_cleanup = state.recording_previews.stop_and_wait().err();
        let error = preview_cleanup.map_or(error.clone(), |cleanup| format!("{error}; {cleanup}"));
        return Err(restore_trigger_snapshot_after_recording_error(
            &state,
            &previous_macros,
            &trigger_baseline,
            error,
        ));
    }
    state
        .recording_ended_by_stop_keys
        .store(false, Ordering::SeqCst);
    *state.recording_profile.lock() = Some(macro_profile.clone());
    *state.recording_edit.lock() = Some(recording_edit.clone());
    *state.recording_trigger_baseline.lock() = Some(trigger_baseline.clone());
    let interruption_signal = state.safety_stop.clone();
    if let Err(error) = state
        .recording_interruptions
        .start(interruption_receiver, move |reason| {
            interruption_signal.signal_recording_discontinuity(reason)
        })
    {
        if let Err(cleanup) = platform::discard_recording(&state.recorder) {
            let error = format!(
                "{error}; recording cleanup failed and the active capture must be discarded: {cleanup}"
            );
            let _ = app.emit("error", error);
            return Ok(RecordingStatus {
                active: true,
                macro_id: Some(macro_profile.id.clone()),
                session_id: Some(recording_session_id),
                macro_profile: Some(macro_profile),
                edit: Some(recording_edit),
                steps: Vec::new(),
                interrupted_reason: None,
            });
        }
        let cleanup = combine_cleanup_results([
            state.recording_previews.stop_and_wait(),
            state.recording_interruptions.stop_and_wait(),
        ])
        .err();
        *state.recording_profile.lock() = None;
        *state.recording_edit.lock() = None;
        *state.recording_trigger_baseline.lock() = None;
        let error = cleanup.map_or(error.clone(), |cleanup| format!("{error}; {cleanup}"));
        return Err(restore_trigger_snapshot_after_recording_error(
            &state,
            &previous_macros,
            &trigger_baseline,
            error,
        ));
    }
    if let Err(error) = ensure_emergency_command_current(expected_emergency_generation, &state) {
        if let Err(cleanup) = platform::discard_recording(&state.recorder) {
            return Err(format!(
                "{error}; stale recording start cleanup remains pending for emergency stop: {cleanup}"
            ));
        }
        let preview_cleanup = state.recording_previews.stop_and_wait().err();
        let interruption_cleanup = state.recording_interruptions.stop_and_wait().err();
        *state.recording_profile.lock() = None;
        *state.recording_edit.lock() = None;
        *state.recording_trigger_baseline.lock() = None;
        let error = [preview_cleanup, interruption_cleanup]
            .into_iter()
            .flatten()
            .fold(error.clone(), |error, cleanup| {
                format!("{error}; {cleanup}")
            });
        return Err(restore_trigger_snapshot_after_recording_error(
            &state,
            &previous_macros,
            &trigger_baseline,
            error,
        ));
    }
    Ok(RecordingStatus {
        active: true,
        macro_id: Some(macro_profile.id.clone()),
        macro_profile: Some(macro_profile),
        session_id: Some(recording_session_id),
        steps: Vec::new(),
        edit: Some(recording_edit),
        interrupted_reason: None,
    })
}

#[tauri::command]
fn finish_recording(
    state: State<'_, AppState>,
    expected_emergency_generation: u64,
    expected_recording_session_id: String,
) -> Result<MacroProfile, String> {
    let _gate = state.record_play_gate.lock();
    ensure_app_running(&state)?;
    let _transaction = state.macro_transaction_gate.lock();
    ensure_emergency_command_current(expected_emergency_generation, &state)?;

    let mut macro_profile = state
        .recording_profile
        .lock()
        .clone()
        .ok_or_else(|| "recording profile is unavailable; discard the recording".to_string())?;
    ensure_recording_session_current(
        platform::recorder_session_id(&state.recorder).as_deref(),
        &expected_recording_session_id,
    )?;
    let capture_result = platform::capture_recording(
        &state.recorder,
        &macro_profile.id,
        &expected_recording_session_id,
    );
    let preview_result = state.recording_previews.stop_and_wait();
    let interruption_result = state.recording_interruptions.stop_and_wait();
    let delivery_result = combine_cleanup_results([preview_result, interruption_result]);
    let captured_steps = match (capture_result, delivery_result) {
        (Ok(steps), Ok(())) => steps,
        (Err(error), Ok(())) | (Ok(_), Err(error)) => return Err(error),
        (Err(capture_error), Err(preview_error)) => {
            return Err(format!("{capture_error}; {preview_error}"))
        }
    };
    let recording_edit = state.recording_edit.lock().clone().ok_or_else(|| {
        "recording edit context is unavailable; discard the recording".to_string()
    })?;
    let captured_steps = if state.recording_ended_by_stop_keys.load(Ordering::SeqCst) {
        recording_tail::without_stop_keys(captured_steps)
    } else {
        captured_steps
    };
    // An empty recording must not replace anything.
    if !captured_steps.is_empty() {
        if recording_edit.replaces_steps() {
            keep_version(&state, &macro_profile).map_err(|error| {
                format!("the recording was not saved yet, because the steps it replaces could not be kept: {error}")
            })?;
        }
        // The first recording of a macro plays in the window it was made in.
        if macro_profile.steps.is_empty()
            && matches!(macro_profile.target, model::TargetSpec::Global)
        {
            if let Some(target) = platform::recorded_window(&state.recorder) {
                macro_profile.target = target;
            }
        }
        macro_profile.steps =
            apply_recording_edit(macro_profile.steps, captured_steps, &recording_edit)?;
    }

    let emergency_commit = state.emergency_commit_gate.lock();
    if let Err(error) = ensure_emergency_command_current(expected_emergency_generation, &state) {
        drop(emergency_commit);
        return Err(error);
    }
    let save_result = state.store.save(macro_profile);
    let conditions_result = match &save_result {
        Ok(saved) if recording_edit.replaces_steps() => {
            drop_conditions_of_removed_steps(&state, saved)
        }
        _ => Ok(()),
    };
    let activation_result = match &save_result {
        Ok(_) => state.triggers.activate_preflighted(),
        Err(_) => Ok(()),
    };
    drop(emergency_commit);

    match (save_result, activation_result) {
        (Ok(saved), Ok(())) => {
            platform::complete_recording(&state.recorder);
            *state.recording_profile.lock() = None;
            *state.recording_edit.lock() = None;
            *state.recording_trigger_baseline.lock() = None;
            // Playback refuses conditions without their step, so this is safe.
            conditions_result.map(|()| saved).map_err(|error| {
                format!("recording was saved, but the checks of the replaced steps could not be removed: {error}")
            })
        }
        (Ok(_), Err(error)) => Err(format!(
            "recording was saved, but macro triggers could not be activated: {error}"
        )),
        (Err(error), _) => Err(error.to_string()),
    }
}

#[tauri::command]
fn discard_recording(state: State<'_, AppState>) -> Result<RecordingStatus, String> {
    let _gate = state.record_play_gate.lock();
    let _transaction = state.macro_transaction_gate.lock();
    let trigger_baseline = state
        .recording_trigger_baseline
        .lock()
        .clone()
        .ok_or_else(|| "recording trigger baseline is unavailable".to_string())?;
    let keep_result = keep_thrown_away_recording(&state);
    platform::discard_recording(&state.recorder)?;
    let preview_result = state.recording_previews.stop_and_wait();
    let interruption_result = state.recording_interruptions.stop_and_wait();
    *state.recording_profile.lock() = None;
    *state.recording_edit.lock() = None;
    *state.recording_trigger_baseline.lock() = None;
    let restoration_result = state
        .triggers
        .restore_from_baseline(&state.store.list(), &trigger_baseline);
    if let Err(error) = &restoration_result {
        let message = format!(
            "recording was discarded, but persisted triggers could not be restored: {error}"
        );
        state.triggers.mark_restoration_failure(message.clone());
    }
    let restoration_result = restoration_result.map_err(|error| {
        format!("recording was discarded, but persisted triggers could not be restored: {error}")
    });
    combine_cleanup_results([
        keep_result,
        preview_result,
        interruption_result,
        restoration_result,
    ])?;
    Ok(RecordingStatus {
        active: false,
        macro_id: None,
        macro_profile: None,
        session_id: None,
        steps: Vec::new(),
        edit: None,
        interrupted_reason: None,
    })
}

fn keep_thrown_away_recording(state: &AppState) -> Result<(), String> {
    let Some(profile) = state.recording_profile.lock().clone() else {
        return Ok(());
    };
    // Throwing away also has to work when the recording cannot be read.
    let Ok(steps) = platform::recorder_session_id(&state.recorder)
        .ok_or_else(|| "recording is not active".to_string())
        .and_then(|session| platform::capture_recording(&state.recorder, &profile.id, &session))
    else {
        return Ok(());
    };
    if steps.is_empty() {
        return Ok(());
    }
    let id = uuid::Uuid::new_v4().to_string();
    let conditions = visual::Plan::empty(windows_key(&id));
    let recording = MacroProfile {
        id,
        name: "Thrown-away recording".into(),
        target: platform::recorded_window(&state.recorder).unwrap_or(model::TargetSpec::Global),
        trigger: TriggerSpec::Manual,
        playback: model::PlaybackConfig::default(),
        notes: String::new(),
        steps,
        ..profile
    };
    state
        .kept
        .keep_removed(kept_macros::RemovedKind::Recording, recording, conditions)
        .map(|_| ())
        .map_err(|error| format!("recording was discarded, but no copy could be kept: {error}"))
}

#[tauri::command]
fn play_macro(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    expected_emergency_generation: u64,
    expected_trigger_revision: Option<u64>,
    trigger_run: Option<u64>,
) -> Result<PlaybackStatus, String> {
    let Some(run) = trigger_run else {
        return start_playback(
            app,
            &state,
            &id,
            expected_emergency_generation,
            expected_trigger_revision,
            None,
        );
    };
    let run = match state.triggers.claim_run(run, &id) {
        RunClaim::Ready(run) => run,
        RunClaim::Ended => return Ok(state.playback.status()),
        RunClaim::Expired(kind) => {
            let reason = "the app took too long to start it";
            if kind == RunKind::Schedule {
                state.triggers.schedules().skipped(&id, reason.into());
            }
            return Err(format!("the macro was not started: {reason}"));
        }
    };
    let result = start_playback(
        app,
        &state,
        &id,
        expected_emergency_generation,
        expected_trigger_revision,
        Some(run.ended.clone()),
    );
    if run.kind == RunKind::Schedule {
        match &result {
            Ok(_) => state.triggers.schedules().started(&id),
            Err(reason) => state.triggers.schedules().skipped(&id, reason.clone()),
        }
    }
    result
}

fn start_playback(
    app: AppHandle,
    state: &State<'_, AppState>,
    id: &str,
    expected_emergency_generation: u64,
    expected_trigger_revision: Option<u64>,
    ended: Option<Arc<AtomicBool>>,
) -> Result<PlaybackStatus, String> {
    let _gate = state.record_play_gate.lock();
    ensure_app_running(state)?;
    ensure_no_visual_operation(state)?;
    let _transaction = state.macro_transaction_gate.lock();
    ensure_emergency_command_current(expected_emergency_generation, state)?;
    if let Some(revision) = expected_trigger_revision {
        state.triggers.ensure_trigger_event_current(revision)?;
    }
    state.triggers.ensure_emergency_stop_available()?;
    ensure_playback_capabilities(&state.platform_capability_snapshot())?;
    ensure_recording_allows_action(platform::recorder_is_active(&state.recorder), "playback")?;
    #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
    {
        if state.final_candidate.recording_is_owned() {
            return Err("stop or discard Final Phase candidate recording before playback".into());
        }
        if !state.final_candidate.playback_is_idle() {
            return Err("Final Phase candidate playback is already active".into());
        }
    }

    let profile = state
        .store
        .get(id)
        .ok_or_else(|| format!("macro '{id}' was not found"))?;
    let plan = state.visual_store.get(visual::MacroKey {
        platform: MacroPlatform::Windows,
        macro_id: profile.id.clone(),
    })?;
    plan.validate_steps(
        &profile
            .steps
            .iter()
            .filter(|s| s.is_enabled())
            .map(|s| s.id())
            .collect::<Vec<_>>(),
    )?;
    plan.validate_match_positions(&profile.steps)?;
    plan.validate_playback(&profile.playback)?;
    plan.validate_flow(&profile.steps)?;
    let visual = visual::VisualExecution {
        plan,
        capture: visual_capture::Capture {
            environment: state.environment.clone(),
            target: visual::CaptureTarget::Windows {
                target: profile.target.clone(),
            },
            target_focus: visual_capture::TargetFocus::Require,
        },
    };
    state.playback.play(
        app,
        profile,
        ended,
        state.emergency_signal_epoch.clone(),
        expected_emergency_generation,
        visual,
        #[cfg(windows)]
        state.safety_stop.clone(),
    )
}

#[tauri::command]
fn pause_macro(app: AppHandle, state: State<'_, AppState>) -> Result<PlaybackStatus, String> {
    #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
    if !state.final_candidate.playback_is_idle() {
        return state.final_candidate.toggle_pause();
    }
    Ok(state.playback.toggle_pause(&app))
}

/// Brings the chosen window back to the front, so that a waiting run goes on.
#[tauri::command]
fn carry_on_macro(state: State<'_, AppState>) -> Result<PlaybackStatus, String> {
    Ok(state.playback.carry_on())
}

#[tauri::command]
fn playback_progress(state: State<'_, AppState>) -> Result<run_watch::RunProgress, String> {
    Ok(state.playback.progress())
}

#[tauri::command]
fn stop_macro(app: AppHandle, state: State<'_, AppState>) -> Result<PlaybackStatus, String> {
    #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
    if !state.final_candidate.playback_is_idle() {
        let candidate = state.final_candidate.stop_playback()?;
        let _ = state.playback.stop(&app);
        return Ok(candidate);
    }
    Ok(state.playback.stop(&app))
}

#[tauri::command]
fn retry_input_cleanup(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<PlatformCapabilitySnapshot, String> {
    state.playback.cancel_and_wait()?;
    #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
    {
        state.final_candidate.stop_playback()?;
        state.final_candidate.retry_cleanup()?;
    }
    let status = state.playback.status();
    let _ = app.emit("playback:state", status);
    Ok(state.platform_capability_snapshot())
}

#[tauri::command]
fn report_renderer_ready(
    webview: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state.renderer_ready.store(true, Ordering::SeqCst);
    #[cfg(target_os = "macos")]
    {
        use std::io::Write;
        use std::path::PathBuf;

        if webview.label() != "main" {
            return Err("renderer readiness is accepted only from the main webview".into());
        }
        let Ok(receipt_path) = std::env::var("AMC_WKWEBVIEW_SMOKE_RECEIPT") else {
            return Ok(());
        };
        let receipt_path = PathBuf::from(receipt_path);
        if !receipt_path.is_absolute() {
            return Err("WKWebView smoke receipt path must be absolute".into());
        }
        let renderer_url = webview.url().map_err(|error| error.to_string())?;
        let receipt = serde_json::json!({
            "schemaVersion": 1,
            "kind": "wkwebviewRendererReady",
            "webview": "main",
            "rendererUrl": renderer_url.as_str(),
            "platform": "macos",
            "evidenceType": "automated",
            "liveInteraction": false,
            "workspaceHydrated": true
        });
        let write_result = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&receipt_path)
            .and_then(|mut file| {
                file.write_all(
                    &serde_json::to_vec_pretty(&receipt)
                        .expect("serialize WKWebView smoke receipt"),
                )
            });
        if let Err(error) = write_result {
            if error.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(format!("failed to write WKWebView smoke receipt: {error}"));
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = webview;
    Ok(())
}

/// The renderer has saved what it could after `app:closing`.
#[tauri::command]
fn finish_closing(window: tauri::WebviewWindow, state: State<'_, AppState>) -> Result<(), String> {
    ensure_closing(state.shutting_down.load(Ordering::SeqCst))?;
    window.destroy().map_err(|error| error.to_string())
}

fn ensure_closing(shutting_down: bool) -> Result<(), String> {
    if shutting_down {
        Ok(())
    } else {
        Err("the app is not closing".into())
    }
}

#[tauri::command]
fn list_targets() -> Result<Vec<TargetWindow>, String> {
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
fn gamepad_status(state: State<'_, AppState>) -> Result<GamepadStatus, String> {
    Ok(state.triggers.gamepad_status())
}

#[tauri::command]
fn trigger_health_status(state: State<'_, AppState>) -> Result<TriggerHealthStatus, String> {
    Ok(state.triggers.health_status())
}

#[tauri::command]
fn schedule_status(state: State<'_, AppState>) -> Result<ScheduleStatus, String> {
    Ok(state.triggers.schedules().status())
}

#[tauri::command]
fn allow_schedules(
    state: State<'_, AppState>,
    expected_emergency_generation: u64,
) -> Result<ScheduleStatus, String> {
    // The safety stop holds this gate while it records its pause.
    let _gate = state.record_play_gate.lock();
    ensure_app_running(&state)?;
    ensure_emergency_command_current(expected_emergency_generation, &state)?;
    state
        .triggers
        .schedules()
        .allow(expected_emergency_generation)
}

#[tauri::command]
fn list_hotkey_statuses(
    state: State<'_, AppState>,
) -> Result<Vec<HotkeyRegistrationStatus>, String> {
    Ok(state.triggers.hotkey_registration_statuses())
}

#[tauri::command]
fn playback_status(state: State<'_, AppState>) -> Result<PlaybackStatus, String> {
    #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
    if !state.final_candidate.playback_is_idle() {
        return Ok(state.final_candidate.playback_status());
    }
    Ok(state.playback.status())
}

#[tauri::command]
fn recording_status(state: State<'_, AppState>) -> Result<RecordingStatus, String> {
    let _gate = state.record_play_gate.lock();
    let macro_profile = state.recording_profile.lock().clone();
    let recording_edit = state.recording_edit.lock().clone();
    let active = platform::recorder_is_active(&state.recorder);
    let steps = if active {
        macro_profile
            .as_ref()
            .map(|profile| platform::preview_recording(&state.recorder, &profile.id))
            .transpose()?
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    Ok(RecordingStatus {
        active,
        macro_id: macro_profile.as_ref().map(|profile| profile.id.clone()),
        macro_profile,
        session_id: platform::recorder_session_id(&state.recorder),
        steps,
        edit: recording_edit,
        interrupted_reason: platform::recorder_interrupted_reason(&state.recorder),
    })
}

#[tauri::command]
fn emergency_stop_hotkey(state: State<'_, AppState>) -> Result<EmergencyStopHotkeyStatus, String> {
    Ok(state.triggers.emergency_stop_hotkey_status())
}

#[tauri::command]
fn platform_capabilities(state: State<'_, AppState>) -> Result<PlatformCapabilitySnapshot, String> {
    Ok(state.platform_capability_snapshot())
}

#[tauri::command]
fn request_platform_capability(
    app: AppHandle,
    state: State<'_, AppState>,
    capability: CapabilityRequestKind,
) -> Result<PlatformCapabilitySnapshot, String> {
    let first_attempt = state.capability_request_attempts.lock().mark(capability);
    if !first_attempt {
        platform::refresh_environment_permissions(&state.environment);
        return Ok(state.platform_capability_snapshot());
    }
    let current = platform::capability_status(capability);
    if current.state != PermissionCapabilityState::Available {
        let _request_result = platform::request_capability(capability);
    }
    state.capability_revision.fetch_add(1, Ordering::SeqCst);
    platform::refresh_environment_permissions(&state.environment);
    let snapshot = state.platform_capability_snapshot();
    app.emit("platform-capabilities:changed", snapshot.clone())
        .map_err(|error| error.to_string())?;
    Ok(snapshot)
}

#[tauri::command]
fn open_platform_capability_settings(
    app: AppHandle,
    capability: CapabilityRequestKind,
) -> Result<(), String> {
    platform::open_capability_settings(&app, capability)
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
    ensure_recording_allows_action(
        platform::recorder_is_active(&state.recorder),
        "changing macros",
    )?;
    validate_macro_profile(state, &macro_profile)?;
    let saved = state
        .store
        .save(macro_profile)
        .map_err(|error| error.to_string())?;
    // A shutdown has turned the triggers off for good.
    if !state.shutting_down.load(Ordering::SeqCst) {
        let _ = state.triggers.refresh(&state.store.list());
    }
    Ok(saved)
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
    run_settings::validate_run_settings(&macro_profile.playback)?;
    state.triggers.validate_profile(macro_profile)
}

fn validate_recording_edit(edit: &RecordingEdit, steps: &[model::InputStep]) -> Result<(), String> {
    let step_count = steps.len();
    match edit {
        RecordingEdit::ReplaceAll => Ok(()),
        RecordingEdit::Insert { index } if *index <= step_count => Ok(()),
        RecordingEdit::ReplaceRange { start, end } if *start < *end && *end <= step_count => {
            // Checked before recording starts, so that no recording is lost.
            let kept = [&steps[..*start], &steps[*end..]].concat();
            loops::validate(&kept).map_err(|_| {
                "the selected steps contain only one end of a loop; select the whole loop or only steps inside it"
                    .to_string()
            })
        }
        RecordingEdit::Insert { .. } => Err("choose a valid recording insertion point".into()),
        RecordingEdit::ReplaceRange { .. } => {
            Err("choose one valid contiguous range to re-record".into())
        }
    }
}

fn apply_recording_edit(
    mut original: Vec<model::InputStep>,
    captured: Vec<model::InputStep>,
    edit: &RecordingEdit,
) -> Result<Vec<model::InputStep>, String> {
    validate_recording_edit(edit, &original)?;
    match edit {
        RecordingEdit::ReplaceAll => Ok(captured),
        RecordingEdit::Insert { index } => {
            original.splice(*index..*index, captured);
            Ok(original)
        }
        RecordingEdit::ReplaceRange { start, end } => {
            original.splice(*start..*end, captured);
            Ok(original)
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecordingSafetyCaptureDisposition {
    Retained,
    Discard,
    CleanupFailed,
}

fn classify_recording_safety_capture(
    cause: &SafetyStopCause,
    capture_succeeded: bool,
    backend_has_retained_draft: bool,
) -> RecordingSafetyCaptureDisposition {
    match cause {
        SafetyStopCause::RecordingDiscontinuity(_) if backend_has_retained_draft => {
            RecordingSafetyCaptureDisposition::Retained
        }
        SafetyStopCause::RecordingDiscontinuity(_) => {
            RecordingSafetyCaptureDisposition::CleanupFailed
        }
        SafetyStopCause::PermissionLoss(_) | SafetyStopCause::EmergencyHotkey
            if capture_succeeded && backend_has_retained_draft =>
        {
            RecordingSafetyCaptureDisposition::Retained
        }
        _ => RecordingSafetyCaptureDisposition::Discard,
    }
}

fn spawn_safety_stop_thread(
    app: AppHandle,
    recording: RecordingRuntime,
    safety: SafetyStopRuntime,
    rx: mpsc::Receiver<SafetyStopRequest>,
) {
    thread::spawn(move || {
        while let Ok(request) = rx.recv() {
            {
                let _commit = safety.commit_gate.lock();
                safety
                    .generation
                    .fetch_max(request.generation, Ordering::SeqCst);
            }
            let _gate = safety.record_play_gate.lock();
            let _transaction = recording.transaction_gate.lock();
            #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
            let final_candidate_playback_active = !safety.final_candidate.playback_is_idle();
            #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
            let final_candidate_playback = safety.final_candidate.stop_playback();
            let shared_playback_status = safety.playback.stop(&app);
            #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
            let playback_status = match final_candidate_playback {
                Ok(status) if final_candidate_playback_active => status,
                Ok(_) => shared_playback_status,
                Err(error) => {
                    let _ = app.emit(
                        "error",
                        format!("Final Phase candidate playback cleanup failed: {error}"),
                    );
                    shared_playback_status
                }
            };
            #[cfg(not(all(target_os = "macos", feature = "macos-final-candidate")))]
            let playback_status = shared_playback_status;
            if let Err(error) = recording.triggers.schedules().pause() {
                let _ = app.emit("error", error);
            }
            let recording_profile = recording.profile.lock().clone();
            let shared_recording_owned = recording_profile.is_some();
            // The stop keys finish a recording and keep it, like the other causes.
            let retain_draft = matches!(
                &request.cause,
                SafetyStopCause::EmergencyHotkey
                    | SafetyStopCause::PermissionLoss(_)
                    | SafetyStopCause::RecordingDiscontinuity(_)
            ) && shared_recording_owned;
            // They are not in a recording that had already ended.
            let ends_capture = retain_draft
                && matches!(request.cause, SafetyStopCause::EmergencyHotkey)
                && !platform::recorder_has_retained_draft(&recording.recorder);
            let (
                shared_recording_stopped,
                shared_recording_draft_retained,
                preview_cleanup_error,
                interruption_cleanup_error,
                recording_capture_cleanup_error,
            ) = if retain_draft {
                let profile = recording_profile
                    .as_ref()
                    .expect("draft retention requires a shared recording profile");
                let capture_result = platform::recorder_session_id(&recording.recorder)
                    .ok_or_else(|| "recording session is unavailable".to_string())
                    .and_then(|session_id| {
                        platform::capture_recording(&recording.recorder, &profile.id, &session_id)
                    });
                let preview_error = recording.previews.stop_and_wait().err();
                let interruption_error = recording.interruptions.stop_and_wait().err();
                let disposition = classify_recording_safety_capture(
                    &request.cause,
                    capture_result.is_ok(),
                    platform::recorder_has_retained_draft(&recording.recorder),
                );
                match disposition {
                    RecordingSafetyCaptureDisposition::Retained => {
                        if ends_capture {
                            recording.ended_by_stop_keys.store(true, Ordering::SeqCst);
                        }
                        if let Err(capture_error) = capture_result {
                            let _ = app.emit(
                                "error",
                                format!(
                                    "recording stopped after a capture discontinuity: {capture_error}"
                                ),
                            );
                        }
                        (false, true, preview_error, interruption_error, None)
                    }
                    RecordingSafetyCaptureDisposition::CleanupFailed => {
                        let detail = capture_result.err().map_or_else(
                            || {
                                "recording capture cleanup completed without confirming retained draft ownership"
                                    .to_string()
                            },
                            |error| {
                                format!(
                                    "recording capture cleanup failed and draft retention was not confirmed: {error}"
                                )
                            },
                        );
                        let _ = app.emit("error", detail.clone());
                        (
                            false,
                            false,
                            preview_error,
                            interruption_error,
                            Some(detail),
                        )
                    }
                    RecordingSafetyCaptureDisposition::Discard => {
                        let capture_error = capture_result.err().unwrap_or_else(|| {
                            "the recorder did not confirm retained draft ownership".into()
                        });
                        let _ = app.emit(
                            "error",
                            format!("the recording could not be kept: {capture_error}"),
                        );
                        match platform::discard_recording(&recording.recorder) {
                            Ok(backend_stopped) => (
                                backend_stopped || shared_recording_owned,
                                false,
                                preview_error,
                                interruption_error,
                                None,
                            ),
                            Err(discard_error) => {
                                let _ = app.emit(
                                    "error",
                                    format!("recording cleanup failed: {discard_error}"),
                                );
                                (false, false, preview_error, interruption_error, None)
                            }
                        }
                    }
                }
            } else {
                match platform::discard_recording(&recording.recorder) {
                    Ok(backend_stopped) => {
                        let preview_error = recording.previews.stop_and_wait().err();
                        let interruption_error = recording.interruptions.stop_and_wait().err();
                        (
                            backend_stopped || shared_recording_owned,
                            false,
                            preview_error,
                            interruption_error,
                            None,
                        )
                    }
                    Err(error) => {
                        let _ = app.emit("error", error);
                        (false, false, None, None, None)
                    }
                }
            };
            #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
            let (recording_stopped, recording_draft_retained) = {
                let mut recording_stopped = shared_recording_stopped;
                let mut recording_draft_retained = shared_recording_draft_retained;
                let retain_candidate_draft = matches!(
                    &request.cause,
                    SafetyStopCause::PermissionLoss(_) | SafetyStopCause::RecordingDiscontinuity(_)
                );
                let stopped = if matches!(&request.cause, SafetyStopCause::EmergencyHotkey) {
                    recording
                        .final_candidate
                        .finish_recording_with_stop_keys()
                        .map(|kept| (false, kept))
                } else {
                    recording
                        .final_candidate
                        .stop_recording_for_safety(retain_candidate_draft)
                };
                match stopped {
                    Ok((stopped, retained)) => {
                        recording_stopped |= stopped;
                        recording_draft_retained |= retained;
                    }
                    Err(error) => {
                        let _ = app.emit(
                            "error",
                            format!("Final Phase candidate recording cleanup failed: {error}"),
                        );
                    }
                }
                (recording_stopped, recording_draft_retained)
            };
            #[cfg(not(all(target_os = "macos", feature = "macos-final-candidate")))]
            let (recording_stopped, recording_draft_retained) =
                (shared_recording_stopped, shared_recording_draft_retained);
            if let Some(error) = preview_cleanup_error {
                let _ = app.emit("error", error);
            }
            if let Some(error) = interruption_cleanup_error {
                let _ = app.emit("error", error);
            }
            let trigger_restoration_error = if shared_recording_stopped {
                *recording.profile.lock() = None;
                *recording.edit.lock() = None;
                let baseline = recording.trigger_baseline.lock().take();
                let restoration = baseline
                    .as_ref()
                    .ok_or_else(|| "recording trigger baseline is unavailable".to_string())
                    .and_then(|baseline| {
                        recording
                            .triggers
                            .restore_from_baseline(&recording.store.list(), baseline)
                    });
                if let Err(error) = restoration {
                    let message = format!(
                        "recording was discarded by a native safety stop, but persisted triggers could not be restored: {error}"
                    );
                    recording.triggers.mark_restoration_failure(message.clone());
                    let _ = app.emit("error", message.clone());
                    Some(message)
                } else {
                    None
                }
            } else {
                None
            };

            match request.cause {
                SafetyStopCause::EmergencyHotkey => {
                    let _ = app.emit(
                        "emergency-stop:fired",
                        EmergencyStopStatus {
                            hotkey: DEFAULT_EMERGENCY_STOP_HOTKEY.to_string(),
                            generation: request.generation,
                            recording_stopped,
                            recording_draft_retained,
                            trigger_restoration_error,
                            playback: playback_status,
                        },
                    );
                }
                SafetyStopCause::PlatformTransition(reason)
                | SafetyStopCause::PermissionLoss(reason)
                | SafetyStopCause::RecordingDiscontinuity(reason) => {
                    let reason = recording_capture_cleanup_error
                        .map_or(reason.clone(), |detail| format!("{reason}; {detail}"));
                    let _ = app.emit(
                        "platform-safety-stop:fired",
                        PlatformSafetyStopStatus {
                            reason,
                            generation: request.generation,
                            recording_stopped,
                            recording_draft_retained,
                            trigger_restoration_error,
                            playback: playback_status,
                        },
                    );
                }
            }
            #[cfg(windows)]
            emergency_keys::note_safety_stop();
            safety.pending.store(false, Ordering::SeqCst);
        }
    });
}

fn advance_shutdown_safety_generation(
    signal_epoch: &AtomicU64,
    committed_generation: &AtomicU64,
    pending: &AtomicBool,
    commit_gate: &Mutex<()>,
) -> u64 {
    pending.store(true, Ordering::SeqCst);
    let generation = signal_epoch.fetch_add(1, Ordering::SeqCst) + 1;
    let _commit = commit_gate.lock();
    committed_generation.fetch_max(generation, Ordering::SeqCst);
    generation
}

fn restore_trigger_snapshot_after_recording_error(
    state: &AppState,
    previous_macros: &[MacroProfile],
    trigger_baseline: &TriggerRecoveryBaseline,
    primary_error: String,
) -> String {
    match state
        .triggers
        .restore_from_baseline(previous_macros, trigger_baseline)
    {
        Ok(()) => primary_error,
        Err(restore_error) => {
            let message = format!(
                "{primary_error}; failed to restore persisted triggers: {restore_error}. Refresh a macro trigger or restart Auto Macro Clicker before using macro triggers"
            );
            state.triggers.mark_restoration_failure(message.clone());
            message
        }
    }
}

fn ensure_emergency_command_current(
    expected_generation: u64,
    state: &AppState,
) -> Result<(), String> {
    let signal_epoch = state.emergency_signal_epoch.load(Ordering::SeqCst);
    let committed_generation = state.emergency_generation.load(Ordering::SeqCst);
    if emergency_command_is_current(
        expected_generation,
        signal_epoch,
        committed_generation,
        state.emergency_stop_pending.load(Ordering::SeqCst),
    ) {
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

fn combine_cleanup_results<const N: usize>(results: [Result<(), String>; N]) -> Result<(), String> {
    let errors: Vec<_> = results.into_iter().filter_map(Result::err).collect();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

fn capability_failure(detail: Option<&str>, fallback: &str) -> String {
    detail.unwrap_or(fallback).to_string()
}

fn ensure_common_native_capabilities(snapshot: &PlatformCapabilitySnapshot) -> Result<(), String> {
    if snapshot.input_cleanup.state != InputCleanupState::Verified {
        return Err(capability_failure(
            snapshot.input_cleanup.detail.as_deref(),
            "held-input cleanup could not be verified",
        ));
    }
    if snapshot.hotkeys.state != HotkeyCapabilityState::Available {
        return Err(capability_failure(
            snapshot.hotkeys.detail.as_deref(),
            "the emergency stop hotkey is unavailable",
        ));
    }
    if snapshot.secure_input.state != SecureInputState::Clear {
        return Err(capability_failure(
            snapshot.secure_input.detail.as_deref(),
            "protected input state is not clear",
        ));
    }
    if snapshot.user_session.state != UserSessionState::Active {
        return Err(capability_failure(
            snapshot.user_session.detail.as_deref(),
            "the active user session cannot be verified",
        ));
    }
    Ok(())
}

fn ensure_recording_capabilities(snapshot: &PlatformCapabilitySnapshot) -> Result<(), String> {
    if snapshot.recording.state != PermissionCapabilityState::Available {
        return Err(capability_failure(
            snapshot.recording.detail.as_deref(),
            "recording permission is not granted",
        ));
    }
    ensure_common_native_capabilities(snapshot)
}

fn ensure_playback_capabilities(snapshot: &PlatformCapabilitySnapshot) -> Result<(), String> {
    if snapshot.input_posting.state != PermissionCapabilityState::Available {
        return Err(capability_failure(
            snapshot.input_posting.detail.as_deref(),
            "input posting permission is not granted",
        ));
    }
    if snapshot.target_control.state != PermissionCapabilityState::Available {
        return Err(capability_failure(
            snapshot.target_control.detail.as_deref(),
            "target control permission is not granted",
        ));
    }
    ensure_common_native_capabilities(snapshot)
}

fn ensure_recording_inactive(recorder_active: bool, profile_present: bool) -> Result<(), String> {
    if recorder_active || profile_present {
        Err("recording is already active".into())
    } else {
        Ok(())
    }
}

fn ensure_recording_allows_action(recording_active: bool, action: &str) -> Result<(), String> {
    if recording_active {
        Err(format!(
            "stop or discard the active recording before {action}"
        ))
    } else {
        Ok(())
    }
}

fn ensure_recording_session_current(
    active_session_id: Option<&str>,
    expected_session_id: &str,
) -> Result<(), String> {
    match active_session_id {
        Some(active) if active == expected_session_id => Ok(()),
        Some(active) => Err(format!(
            "recording session changed from '{expected_session_id}' to '{active}'; the current recording was left active"
        )),
        None => Err("recording session is unavailable; discard the recording".into()),
    }
}

fn emergency_command_is_current(
    expected_generation: u64,
    signal_epoch: u64,
    committed_generation: u64,
    emergency_stop_pending: bool,
) -> bool {
    !emergency_stop_pending
        && signal_epoch == expected_generation
        && committed_generation == expected_generation
}

fn ensure_no_visual_operation(state: &AppState) -> Result<(), String> {
    if state.visual_operation.load(Ordering::SeqCst) {
        return Err(
            "wait for the screen picker, visual capture or test to finish before starting native work".into(),
        );
    }
    Ok(())
}
struct VisualOperation(Arc<AtomicBool>);
impl Drop for VisualOperation {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}
fn reserve_visual_operation(flag: Arc<AtomicBool>) -> Result<VisualOperation, String> {
    flag.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .map_err(|_| "a screen picker, visual capture or test is already running")?;
    Ok(VisualOperation(flag))
}
struct VisualCancellation {
    epoch: Arc<AtomicU64>,
    shutting_down: Arc<AtomicBool>,
    expected: u64,
}
impl VisualCancellation {
    fn is_cancelled(&self) -> bool {
        self.shutting_down.load(Ordering::SeqCst)
            || self.epoch.load(Ordering::SeqCst) != self.expected
    }
}
fn begin_visual_operation(
    state: &AppState,
    expected: u64,
) -> Result<(VisualOperation, VisualCancellation), String> {
    let _gate = state.record_play_gate.lock();
    ensure_visual_idle(state)?;
    ensure_emergency_command_current(expected, state)?;
    let cancellation = VisualCancellation {
        epoch: state.emergency_signal_epoch.clone(),
        shutting_down: state.shutting_down.clone(),
        expected,
    };
    let operation = reserve_visual_operation(state.visual_operation.clone())?;
    Ok((operation, cancellation))
}
fn ensure_visual_idle(state: &AppState) -> Result<(), String> {
    ensure_app_running(state)?;
    ensure_no_visual_operation(state)?;
    if platform::recorder_is_active(&state.recorder)
        || state.playback.status().state != PlaybackState::Idle
    {
        return Err(
            "stop recording and playback before editing or testing visual conditions".into(),
        );
    }
    #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
    if state.final_candidate.recording_is_owned() || !state.final_candidate.playback_is_idle() {
        return Err(
            "stop candidate recording and playback before editing or testing visual conditions"
                .into(),
        );
    }
    Ok(())
}
#[tauri::command]
fn get_visual_conditions(
    state: State<'_, AppState>,
    key: visual::MacroKey,
) -> Result<visual::Plan, String> {
    state.visual_store.get(key)
}
#[tauri::command]
fn save_visual_conditions(state: State<'_, AppState>, plan: visual::Plan) -> Result<(), String> {
    let _gate = state.record_play_gate.lock();
    let _transaction = state.macro_transaction_gate.lock();
    ensure_visual_idle(&state)?;
    state.visual_store.save(plan)
}
#[tauri::command]
fn visual_capture_permission(state: State<'_, AppState>, request: bool) -> Result<bool, String> {
    let _gate = state.record_play_gate.lock();
    ensure_visual_idle(&state)?;
    Ok(visual_capture::permission(request))
}
/// While a check is edited, the chosen window of a Mac can be gone as well.
fn plain_capture_error(error: String) -> String {
    #[cfg(target_os = "macos")]
    let error = mac_words::window_error(error);
    error
}
#[tauri::command]
async fn capture_visual_reference(
    state: State<'_, AppState>,
    rect: visual::Rect,
    target: visual::CaptureTarget,
    expected_emergency_generation: u64,
) -> Result<visual::Reference, String> {
    let (operation, cancellation) = begin_visual_operation(&state, expected_emergency_generation)?;
    rect.validate()?;
    if rect.width as u64 * rect.height as u64 > 262144 {
        return Err("reference is limited to 262144 pixels".into());
    }
    let capture = visual_capture::Capture {
        environment: state.environment.clone(),
        target,
        target_focus: visual_capture::TargetFocus::BringForward,
    };
    tauri::async_runtime::spawn_blocking(move || {
        let _operation = operation;
        visual::Reference::from_raster(capture.capture(&visual::Scope::Region { rect }, &|| {
            cancellation.is_cancelled()
        })?)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(plain_capture_error)
}
#[tauri::command]
async fn test_visual_condition(
    state: State<'_, AppState>,
    rule: visual::Rule,
    target: visual::CaptureTarget,
    expected_emergency_generation: u64,
) -> Result<detectors::Detection, String> {
    let (operation, cancellation) = begin_visual_operation(&state, expected_emergency_generation)?;
    let mut plan = visual::Plan::empty(visual::MacroKey {
        platform: MacroPlatform::Windows,
        macro_id: "preview".into(),
    });
    plan.rules.push(rule.clone());
    plan.validate()?;
    let capture = visual_capture::Capture {
        environment: state.environment.clone(),
        target,
        target_focus: visual_capture::TargetFocus::BringForward,
    };
    tauri::async_runtime::spawn_blocking(move || {
        let _operation = operation;
        // No macro is running, so there are no variables to compare.
        capture.evaluate(&rule.detector, &Default::default(), &|| {
            cancellation.is_cancelled()
        })
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(plain_capture_error)
}
#[tauri::command]
async fn pick_from_screen(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    mode: screen_picker::PickMode,
    expected_emergency_generation: u64,
) -> Result<Option<screen_picker::Selection>, String> {
    let (operation, cancellation) = begin_visual_operation(&state, expected_emergency_generation)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _operation = operation;
        screen_picker::pick(&window, mode, &|| cancellation.is_cancelled())
    })
    .await
    .map_err(|e| e.to_string())?
}

pub fn run() {
    let app = tauri::Builder::default()
        // By default, tao registers for raw keyboard input while its window has
        // focus. Windows then skips this process's low-level keyboard hooks, so
        // recording and the emergency stop would miss keys pressed in the app.
        .device_event_filter(tauri::DeviceEventFilter::Always)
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
            bundle::recover(&data_dir)?;
            let store = MacroStore::open(data_dir.join("macros.json"))?;
            let visual_store = visual::VisualStore::new(data_dir.join("visual-conditions.json"));
            let state = AppState::new(
                store,
                visual_store,
                kept_macros::KeptMacros::new(data_dir.join("kept-macros.json")),
                data_dir.join("schedules-paused"),
                app.handle().clone(),
            )
            .map_err(std::io::Error::other)?;
            if let Err(error) = state.triggers.restore(&state.store.list()) {
                let _ = app.emit("error", error);
            }
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_visual_conditions,
            save_visual_conditions,
            visual_capture_permission,
            capture_visual_reference,
            test_visual_condition,
            pick_from_screen,
            list_macros,
            export_macro_bundle,
            preview_macro_bundle,
            import_macro_bundle,
            export_stored_macros,
            list_inactive_schema_v2,
            list_inactive_schema_v1,
            export_inactive_schema_v1,
            inspect_inactive_schema_v1,
            export_inactive_schema_v2,
            inspect_inactive_schema_v2,
            import_schema_v2,
            save_macos_macro,
            delete_macos_macro,
            inspect_macro_import,
            split_macro_import,
            schema_v2_upgrade_status,
            restore_pre_v2_backup,
            save_macro,
            save_macro_with_conditions,
            delete_macro,
            list_removed_macros,
            restore_removed_macro,
            list_macro_versions,
            restore_macro_version,
            start_recording,
            finish_recording,
            discard_recording,
            play_macro,
            pause_macro,
            carry_on_macro,
            playback_progress,
            stop_macro,
            retry_input_cleanup,
            report_renderer_ready,
            finish_closing,
            list_targets,
            select_macos_target,
            final_candidate_gate_state,
            final_candidate_play_macos_profile,
            final_candidate_start_macos_recording,
            final_candidate_finish_macos_recording,
            final_candidate_discard_macos_recording,
            final_candidate_macos_recording_status,
            final_candidate_macos_pointer_position,
            bind_trigger,
            unbind_trigger,
            gamepad_status,
            trigger_health_status,
            schedule_status,
            allow_schedules,
            list_hotkey_statuses,
            playback_status,
            recording_status,
            emergency_stop_hotkey,
            platform_capabilities,
            request_platform_capability,
            open_platform_capability_settings
        ])
        .build(tauri::generate_context!())
        .expect("error while building Auto Macro Clicker");

    let mut exit_cleanup_done = false;
    let mut closing = false;
    app.run(move |app_handle, event| {
        #[cfg(all(target_os = "macos", feature = "macos-final-candidate"))]
        if let tauri::RunEvent::WindowEvent {
            label,
            event: tauri::WindowEvent::Focused(focused),
            ..
        } = &event
        {
            if label == "main" {
                if let Some(state) = app_handle.try_state::<AppState>() {
                    state.final_candidate.set_app_frontmost(*focused);
                }
            }
        }
        if let tauri::RunEvent::WindowEvent {
            label,
            event: tauri::WindowEvent::CloseRequested { api, .. },
            ..
        } = &event
        {
            let window = app_handle.get_webview_window(label);
            if let (Some(window), Some(state)) = (window, app_handle.try_state::<AppState>()) {
                // Held input is released first. Saving never delays that.
                run_exit_cleanup(&mut exit_cleanup_done, || state.shutdown());
                if state.renderer_ready.load(Ordering::SeqCst)
                    && wait_for_last_changes(
                        &mut closing,
                        CLOSING_SAVE_TIMEOUT,
                        || window.emit("app:closing", ()).is_ok(),
                        {
                            let window = window.clone();
                            move || {
                                let _ = window.destroy();
                            }
                        },
                    )
                {
                    api.prevent_close();
                }
            }
        }
        // Closing the last window sends ExitRequested and then Exit. Quitting a Mac
        // app from its menu, with Cmd+Q or by logging out sends only Exit.
        if matches!(
            event,
            tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit
        ) {
            if let Some(state) = app_handle.try_state::<AppState>() {
                run_exit_cleanup(&mut exit_cleanup_done, || state.shutdown());
            }
        }
    });
}

/// How long the window stays open for the renderer to save the last changes.
const CLOSING_SAVE_TIMEOUT: Duration = Duration::from_secs(2);

/// Asks the renderer once to save. True when the window has to stay open for that.
/// A renderer that does not answer cannot keep it open longer than the timeout.
fn wait_for_last_changes(
    closing: &mut bool,
    timeout: Duration,
    ask: impl FnOnce() -> bool,
    close: impl FnOnce() + Send + 'static,
) -> bool {
    if *closing {
        return true;
    }
    if !ask() {
        return false;
    }
    let timer = thread::Builder::new()
        .name("amc-closing".into())
        .spawn(move || {
            thread::sleep(timeout);
            close();
        });
    *closing = timer.is_ok();
    *closing
}

/// Runs the cleanup until it has succeeded once, so a later exit event retries
/// only a failed one.
fn run_exit_cleanup(done: &mut bool, shutdown: impl FnOnce() -> Result<(), String>) {
    if *done {
        return;
    }
    match shutdown() {
        Ok(()) => *done = true,
        Err(_) => {
            eprintln!("failed to cleanly stop native input during shutdown");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn visual_capture_ownership_is_exclusive_and_released_on_terminal_error() {
        let flag = Arc::new(AtomicBool::new(false));
        let result = (|| -> Result<(), String> {
            let _owner = reserve_visual_operation(flag.clone())?;
            assert!(flag.load(Ordering::SeqCst));
            assert!(reserve_visual_operation(flag.clone()).is_err());
            Err("capture failed".into())
        })();
        assert!(result.is_err());
        assert!(!flag.load(Ordering::SeqCst));
        assert!(reserve_visual_operation(flag).is_ok());
    }

    #[test]
    fn visual_operation_keeps_admission_generation_through_validation() {
        let flag = Arc::new(AtomicBool::new(false));
        let epoch = Arc::new(AtomicU64::new(7));
        let shutting_down = Arc::new(AtomicBool::new(false));
        let validation = Arc::new(std::sync::Barrier::new(2));
        let resume = Arc::new(std::sync::Barrier::new(2));
        let worker = {
            let flag = flag.clone();
            let epoch = epoch.clone();
            let shutting_down = shutting_down.clone();
            let validation = validation.clone();
            let resume = resume.clone();
            thread::spawn(move || {
                let _owner = reserve_visual_operation(flag).unwrap();
                let cancellation = VisualCancellation {
                    epoch,
                    shutting_down,
                    expected: 7,
                };
                assert!(!cancellation.is_cancelled());
                validation.wait();
                resume.wait();
                // No capture/focus may begin after this cancelled admission.
                assert!(cancellation.is_cancelled());
            })
        };
        validation.wait();
        assert!(flag.load(Ordering::SeqCst));
        epoch.fetch_add(1, Ordering::SeqCst);
        resume.wait();
        worker.join().unwrap();
        assert!(!flag.load(Ordering::SeqCst));
        assert!(!emergency_command_is_current(7, 8, 8, false));
        assert!(!emergency_command_is_current(8, 8, 8, true));
    }

    #[test]
    fn visual_operation_cancels_as_soon_as_shutdown_starts() {
        let shutting_down = Arc::new(AtomicBool::new(false));
        let cancellation = VisualCancellation {
            epoch: Arc::new(AtomicU64::new(0)),
            shutting_down: shutting_down.clone(),
            expected: 0,
        };
        assert!(!cancellation.is_cancelled());
        shutting_down.store(true, Ordering::SeqCst);
        assert!(cancellation.is_cancelled());
    }

    #[test]
    fn read_only_build_identity_matches_the_compiled_gate() {
        let identity: serde_json::Value = serde_json::from_str(&build_identity_json()).unwrap();
        assert_eq!(identity.as_object().unwrap().len(), 3);
        assert_eq!(identity["kind"], "autoMacroClickerBuildIdentity");
        assert_eq!(identity["sourceCommit"], env!("AMC_BUILD_GIT_COMMIT"));
        assert_eq!(identity["capabilityGate"], final_candidate_gate_state());
    }

    #[test]
    fn target_selection_failures_are_classified_without_unsafe_fallbacks() {
        let cases = [
            (
                "Accessibility permission was revoked",
                TargetSelectionFailureKind::PermissionLost,
            ),
            (
                "Secure Input protects this destination",
                TargetSelectionFailureKind::ProtectedDestination,
            ),
            (
                "multiple matching windows are ambiguous",
                TargetSelectionFailureKind::AmbiguousTarget,
            ),
            (
                "target identity changed after a session transition",
                TargetSelectionFailureKind::StaleTarget,
            ),
            (
                "the selected window is no longer available",
                TargetSelectionFailureKind::MissingTarget,
            ),
            (
                "frontmost activation was refused",
                TargetSelectionFailureKind::FocusRefused,
            ),
            (
                "unexpected AX backend response",
                TargetSelectionFailureKind::BackendError,
            ),
            (
                "Accessibility window correlation is ambiguous",
                TargetSelectionFailureKind::AmbiguousTarget,
            ),
            (
                "no complete public-API Accessibility window correlation",
                TargetSelectionFailureKind::MissingTarget,
            ),
        ];

        for (detail, expected) in cases {
            assert_eq!(
                classify_target_selection_failure(detail),
                expected,
                "{detail}"
            );
        }
    }

    #[test]
    fn macos_discovery_target_ids_accept_only_the_opaque_contract() {
        assert!(valid_macos_discovery_target_id(
            "macos-target:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        ));
        assert!(!valid_macos_discovery_target_id(
            "macos-target:raw-window-42"
        ));
        assert!(!valid_macos_discovery_target_id(
            "macos-target:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdeg"
        ));
        assert!(!valid_macos_discovery_target_id(
            "windows-target:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        ));
        assert!(!valid_macos_discovery_target_id(
            "macos-target:0123456789abcdef0123456789abcdef"
        ));
    }

    #[test]
    fn emergency_epoch_rejects_commands_queued_before_or_during_stop() {
        assert!(emergency_command_is_current(0, 0, 0, false));
        assert!(!emergency_command_is_current(0, 1, 0, true));
        assert!(!emergency_command_is_current(0, 1, 1, true));
        assert!(!emergency_command_is_current(1, 1, 1, true));
        assert!(emergency_command_is_current(1, 1, 1, false));
    }

    #[test]
    fn shutdown_advances_and_commits_safety_generation_before_cleanup() {
        let signal_epoch = AtomicU64::new(3);
        let committed_generation = AtomicU64::new(3);
        let pending = AtomicBool::new(false);
        let commit_gate = Mutex::new(());

        let generation = advance_shutdown_safety_generation(
            &signal_epoch,
            &committed_generation,
            &pending,
            &commit_gate,
        );

        assert_eq!(generation, 4);
        assert_eq!(signal_epoch.load(Ordering::SeqCst), 4);
        assert_eq!(committed_generation.load(Ordering::SeqCst), 4);
        assert!(pending.load(Ordering::SeqCst));
    }

    #[test]
    fn capability_event_shutdown_timeout_retains_worker_for_retry() {
        let (tx, rx) = mpsc::channel();
        // The worker stays blocked until released, so a slow machine cannot let
        // it finish inside the timeout.
        let (release_tx, release_rx) = mpsc::channel();
        let join = thread::spawn(move || {
            let CapabilityEventCommand::Shutdown(stopped) = rx.recv().unwrap() else {
                panic!("expected shutdown command");
            };
            release_rx.recv().unwrap();
            let _ = stopped.try_send(());
        });
        let runtime = CapabilityEventRuntime {
            tx,
            join: Mutex::new(Some(join)),
        };

        assert!(runtime
            .shutdown_with_timeout(Duration::from_millis(5))
            .unwrap_err()
            .contains("timed out"));
        assert!(runtime.join.lock().is_some());
        release_tx.send(()).unwrap();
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
    fn duplicate_recording_start_is_rejected_before_preflight() {
        assert_eq!(
            ensure_recording_inactive(true, true).unwrap_err(),
            "recording is already active"
        );
        assert!(ensure_recording_inactive(false, true).is_err());
        assert!(ensure_recording_inactive(true, false).is_err());
        assert!(ensure_recording_inactive(false, false).is_ok());
    }

    #[test]
    fn active_recording_blocks_playback_and_macro_mutation() {
        assert_eq!(
            ensure_recording_allows_action(true, "playback").unwrap_err(),
            "stop or discard the active recording before playback"
        );
        assert_eq!(
            ensure_recording_allows_action(true, "changing macros").unwrap_err(),
            "stop or discard the active recording before changing macros"
        );
        assert!(ensure_recording_allows_action(false, "playback").is_ok());
    }

    #[test]
    fn stale_finalization_is_rejected_before_current_recording_cleanup() {
        assert!(ensure_recording_session_current(Some("session-2"), "session-2").is_ok());
        let error = ensure_recording_session_current(Some("session-2"), "session-1")
            .expect_err("a stale finalization must not reach recorder or preview cleanup");
        assert!(error.contains("session-1"));
        assert!(error.contains("session-2"));
        assert!(error.contains("left active"));
        assert!(ensure_recording_session_current(None, "session-1").is_err());
    }

    #[test]
    fn recording_discontinuity_teardown_failure_is_never_reported_as_retained() {
        let discontinuity =
            SafetyStopCause::RecordingDiscontinuity("recording callback queue overflowed".into());
        assert_eq!(
            classify_recording_safety_capture(&discontinuity, false, false),
            RecordingSafetyCaptureDisposition::CleanupFailed
        );
        assert_eq!(
            classify_recording_safety_capture(&discontinuity, false, true),
            RecordingSafetyCaptureDisposition::Retained
        );

        let permission_loss = SafetyStopCause::PermissionLoss("permission revoked".into());
        assert_eq!(
            classify_recording_safety_capture(&permission_loss, false, true),
            RecordingSafetyCaptureDisposition::Discard
        );
        assert_eq!(
            classify_recording_safety_capture(&permission_loss, true, true),
            RecordingSafetyCaptureDisposition::Retained
        );

        // The stop keys end a recording and keep it.
        let stop_keys = SafetyStopCause::EmergencyHotkey;
        assert_eq!(
            classify_recording_safety_capture(&stop_keys, true, true),
            RecordingSafetyCaptureDisposition::Retained
        );
        assert_eq!(
            classify_recording_safety_capture(&stop_keys, false, true),
            RecordingSafetyCaptureDisposition::Discard
        );
    }

    fn available_capabilities() -> PlatformCapabilitySnapshot {
        PlatformCapabilitySnapshot {
            revision: 0,
            platform: RuntimePlatform::Windows,
            recording: CapabilityStatus::new(PermissionCapabilityState::Available, None),
            input_posting: CapabilityStatus::new(PermissionCapabilityState::Available, None),
            target_control: CapabilityStatus::new(PermissionCapabilityState::Available, None),
            hotkeys: CapabilityStatus::new(HotkeyCapabilityState::Available, None),
            secure_input: CapabilityStatus::new(SecureInputState::Clear, None),
            user_session: CapabilityStatus::new(UserSessionState::Active, None),
            input_cleanup: CapabilityStatus::new(InputCleanupState::Verified, None),
            request_attempts: CapabilityRequestAttempts::default(),
        }
    }

    #[test]
    fn native_capability_preflight_fails_closed() {
        let mut snapshot = available_capabilities();
        assert!(ensure_recording_capabilities(&snapshot).is_ok());
        assert!(ensure_playback_capabilities(&snapshot).is_ok());

        snapshot.recording = CapabilityStatus::new(
            PermissionCapabilityState::NotGranted,
            Some("recording denied".into()),
        );
        assert_eq!(
            ensure_recording_capabilities(&snapshot).unwrap_err(),
            "recording denied"
        );

        snapshot.recording = CapabilityStatus::new(PermissionCapabilityState::Available, None);
        snapshot.secure_input = CapabilityStatus::new(SecureInputState::Unknown, None);
        assert!(ensure_recording_capabilities(&snapshot).is_err());
        assert!(ensure_playback_capabilities(&snapshot).is_err());

        snapshot.secure_input = CapabilityStatus::new(SecureInputState::Clear, None);
        snapshot.input_cleanup = CapabilityStatus::new(
            InputCleanupState::Unverified,
            Some("held release receipt missing".into()),
        );
        assert_eq!(
            ensure_playback_capabilities(&snapshot).unwrap_err(),
            "held release receipt missing"
        );
    }

    #[test]
    fn capability_request_attempts_are_idempotent() {
        let mut attempts = CapabilityRequestAttempts::default();

        assert!(attempts.mark(CapabilityRequestKind::Recording));
        assert!(!attempts.mark(CapabilityRequestKind::Recording));
        assert!(attempts.recording);
        assert!(!attempts.input_posting);
        assert!(!attempts.target_control);
    }

    #[test]
    fn closing_waits_once_for_the_last_changes_and_never_for_long() {
        let (closed_tx, closed_rx) = mpsc::channel();
        let mut closing = false;
        let mut asked = 0;
        for _ in 0..2 {
            let closed_tx = closed_tx.clone();
            assert!(wait_for_last_changes(
                &mut closing,
                Duration::from_millis(20),
                || {
                    asked += 1;
                    true
                },
                move || closed_tx.send(()).unwrap(),
            ));
        }
        drop(closed_tx);
        assert_eq!(asked, 1);
        assert_eq!(closed_rx.recv_timeout(Duration::from_secs(5)), Ok(()));
        assert!(closed_rx.recv_timeout(Duration::from_secs(5)).is_err());
    }

    #[test]
    fn closing_does_not_wait_for_a_renderer_that_cannot_be_asked() {
        let mut closing = false;
        assert!(!wait_for_last_changes(
            &mut closing,
            Duration::ZERO,
            || false,
            || panic!("nothing has to be closed later"),
        ));
        assert!(!closing);
        assert!(ensure_closing(false).is_err());
        assert!(ensure_closing(true).is_ok());
    }

    #[test]
    fn exit_cleanup_runs_once_and_retries_only_after_a_failure() {
        let mut done = false;
        let mut runs = 0;
        for result in [Err("release failed".to_string()), Ok(()), Ok(())] {
            run_exit_cleanup(&mut done, || {
                runs += 1;
                result
            });
        }
        assert!(done);
        assert_eq!(runs, 2);
    }

    #[test]
    fn shutdown_cleanup_reports_every_backend_failure_in_order() {
        assert_eq!(
            combine_cleanup_results([
                Err("playback release failed".into()),
                Err("recorder cleanup failed".into()),
                Err("preview cleanup failed".into()),
                Err("hotkey cleanup failed".into()),
            ])
            .unwrap_err(),
            "playback release failed; recorder cleanup failed; preview cleanup failed; hotkey cleanup failed"
        );
        assert!(combine_cleanup_results([Ok(()), Ok(())]).is_ok());
    }

    #[test]
    fn recording_edits_splice_captured_steps_atomically() {
        let wait = |id: &str| model::InputStep::Wait {
            id: id.into(),
            enabled: true,
            delay_ms: 0,
            duration_ms: 10,
        };

        let inserted = apply_recording_edit(
            vec![wait("one"), wait("three")],
            vec![wait("two")],
            &RecordingEdit::Insert { index: 1 },
        )
        .expect("insert recording");
        let ids: Vec<_> = inserted
            .iter()
            .map(|step| match step {
                model::InputStep::Wait { id, .. } => id.as_str(),
                _ => "",
            })
            .collect();
        assert_eq!(ids, ["one", "two", "three"]);

        let marker = |kind: &str| -> model::InputStep {
            let count = if kind == "loopStart" {
                r#","count":2"#
            } else {
                ""
            };
            serde_json::from_str(&format!(
                r#"{{"type":"{kind}","id":"{kind}","enabled":true,"delayMs":0{count}}}"#
            ))
            .unwrap()
        };
        let looped = vec![marker("loopStart"), wait("in"), marker("loopEnd")];
        for (start, end, allowed) in [(0, 2, false), (1, 3, false), (1, 2, true), (0, 3, true)] {
            let edit = RecordingEdit::ReplaceRange { start, end };
            let result = validate_recording_edit(&edit, &looped);
            assert_eq!(result.is_ok(), allowed, "{start}..{end}");
        }

        let replaced = apply_recording_edit(
            vec![wait("one"), wait("old-a"), wait("old-b"), wait("four")],
            vec![wait("new")],
            &RecordingEdit::ReplaceRange { start: 1, end: 3 },
        )
        .expect("replace recording");
        let ids: Vec<_> = replaced
            .iter()
            .map(|step| match step {
                model::InputStep::Wait { id, .. } => id.as_str(),
                _ => "",
            })
            .collect();
        assert_eq!(ids, ["one", "new", "four"]);
    }
}
