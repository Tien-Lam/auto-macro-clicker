//! Explicit opt-in composition of the reviewed macOS native cores.
//!
//! This module is compiled only for the explicit `macos-final-candidate`
//! feature on macOS. It does not activate schema-v2 storage or normal shipping
//! builds. An opt-in validation build can execute an inspected draft
//! through the real lifecycle, target, recorder, playback, and cleanup paths;
//! Global playback remains refused by the playback core.

use std::{
    collections::HashSet,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    thread::JoinHandle,
};

use parking_lot::Mutex;
use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::{
    lifecycle::RecordingInterruptionRuntime,
    macos_playback::{CleanupState, MacosPlaybackCore, NativePlaybackAdapter, PlaybackControl},
    macos_recording::{MacosRecorderCore, NativeSessionEventTapAdapter},
    model::{
        PermissionCapabilityState, PlatformCapabilitySnapshot, PlaybackState, PlaybackStatus,
        SecureInputState, UserSessionState,
    },
    platform, recording_tail,
    schema_v2::{
        MacroPlatform, SchemaV2InputStep, SchemaV2MacroProfile, SchemaV2TargetSpec,
        SchemaV2WindowTarget,
    },
    triggers::SafetyStopSignal,
};

type NativeRecorder = MacosRecorderCore<NativeSessionEventTapAdapter>;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FinalCandidateGateState {
    pub(crate) enabled: bool,
    pub(crate) gate: &'static str,
    pub(crate) native_recording: bool,
    pub(crate) selected_window_playback: bool,
    pub(crate) global_playback: bool,
    pub(crate) storage_activation: bool,
}

impl FinalCandidateGateState {
    pub(crate) fn enabled() -> Self {
        Self {
            enabled: true,
            gate: match option_env!("AMC_MACOS_BUILD_CLASS") {
                Some("final-candidate") => "macos-final-candidate",
                _ => "macos-local-development",
            },
            native_recording: true,
            selected_window_playback: true,
            global_playback: false,
            storage_activation: false,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FinalCandidateRecordingStatus {
    pub(crate) active: bool,
    pub(crate) draft_retained: bool,
    pub(crate) session_id: Option<String>,
    pub(crate) macro_profile: Option<SchemaV2MacroProfile>,
    pub(crate) steps: Vec<SchemaV2InputStep>,
}

struct PlaybackOwner {
    status: PlaybackStatus,
    cancelled: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    pause_epoch: Arc<AtomicU64>,
    join: Option<JoinHandle<()>>,
}

impl Default for PlaybackOwner {
    fn default() -> Self {
        Self {
            status: PlaybackStatus {
                state: PlaybackState::Idle,
                macro_id: None,
            },
            cancelled: Arc::new(AtomicBool::new(false)),
            paused: Arc::new(AtomicBool::new(false)),
            pause_epoch: Arc::new(AtomicU64::new(0)),
            join: None,
        }
    }
}

#[derive(Default)]
struct RecordingOwner {
    recorder: Option<NativeRecorder>,
    profile: Option<SchemaV2MacroProfile>,
    session_id: Option<String>,
    draft_retained: bool,
}

struct FinalCandidateInner {
    app: AppHandle,
    environment: Arc<platform::Environment>,
    playback: Arc<MacosPlaybackCore<NativePlaybackAdapter>>,
    playback_owner: Mutex<PlaybackOwner>,
    recording_owner: Mutex<RecordingOwner>,
    recording_interruptions: RecordingInterruptionRuntime,
    app_frontmost: Arc<AtomicBool>,
    emergency_generation: Arc<AtomicU64>,
    safety_stop: SafetyStopSignal,
}

#[derive(Clone)]
pub(crate) struct FinalCandidateRuntime {
    inner: Arc<FinalCandidateInner>,
}

impl FinalCandidateRuntime {
    pub(crate) fn new(
        app: AppHandle,
        environment: Arc<platform::Environment>,
        emergency_generation: Arc<AtomicU64>,
        safety_stop: SafetyStopSignal,
    ) -> Self {
        let adapter = NativePlaybackAdapter::new(environment.clone());
        Self {
            inner: Arc::new(FinalCandidateInner {
                environment,
                app,
                playback: Arc::new(MacosPlaybackCore::new(adapter)),
                playback_owner: Mutex::new(PlaybackOwner::default()),
                recording_owner: Mutex::new(RecordingOwner::default()),
                recording_interruptions: RecordingInterruptionRuntime::default(),
                app_frontmost: Arc::new(AtomicBool::new(false)),
                emergency_generation,
                safety_stop,
            }),
        }
    }

    pub(crate) fn set_app_frontmost(&self, frontmost: bool) {
        self.inner.app_frontmost.store(frontmost, Ordering::SeqCst);
    }

    pub(crate) fn playback_status(&self) -> PlaybackStatus {
        self.inner.playback_owner.lock().status.clone()
    }

    pub(crate) fn playback_is_idle(&self) -> bool {
        self.playback_status().state == PlaybackState::Idle
    }

    pub(crate) fn cleanup_is_verified(&self) -> bool {
        self.inner.playback.cleanup_state() == CleanupState::Verified
    }

    pub(crate) fn play(
        &self,
        profile: SchemaV2MacroProfile,
        generation: Arc<AtomicU64>,
        expected_generation: u64,
        visual: crate::visual::VisualExecution,
    ) -> Result<PlaybackStatus, String> {
        profile.validate()?;
        if profile.platform != MacroPlatform::Macos {
            return Err("Final Phase candidate playback requires a macOS schema-v2 profile".into());
        }
        if self.recording_is_owned() {
            return Err("stop or discard Final Phase candidate recording before playback".into());
        }

        let mut owner = self.inner.playback_owner.lock();
        if owner.status.state != PlaybackState::Idle {
            return Err("Final Phase candidate playback is already active".into());
        }
        if owner.join.as_ref().is_some_and(|join| !join.is_finished()) {
            return Err("Final Phase candidate playback worker is still active".into());
        }
        if let Some(join) = owner.join.take() {
            join.join()
                .map_err(|_| "Final Phase candidate playback worker panicked".to_string())?;
        }

        let cancelled = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));
        let pause_epoch = Arc::new(AtomicU64::new(0));
        owner.pause_epoch = pause_epoch.clone();
        owner.cancelled = cancelled.clone();
        owner.paused = paused.clone();
        owner.status = PlaybackStatus {
            state: PlaybackState::Running,
            macro_id: Some(profile.id.clone()),
        };
        let status = owner.status.clone();
        let _ = self.inner.app.emit("playback:state", status.clone());

        let runtime = self.clone();
        let waits = self.clone();
        let core = self.inner.playback.clone();
        let app = self.inner.app.clone();
        let join = std::thread::Builder::new()
            .name("amc-final-candidate-playback".into())
            .spawn(move || {
                let (stopped, generation_now) = (cancelled.clone(), generation.clone());
                let result = core.execute_with_visual(
                    &profile,
                    PlaybackControl {
                        expected_generation,
                        generation,
                        cancelled,
                        paused,
                        pause_epoch,
                        visual_pause: None,
                        show_waiting: Arc::new(move |waiting| waits.show_waiting(waiting)),
                    },
                    Some(&visual),
                );
                let status = {
                    let mut owner = runtime.inner.playback_owner.lock();
                    owner.status = PlaybackStatus {
                        state: PlaybackState::Idle,
                        macro_id: None,
                    };
                    owner.status.clone()
                };
                // A stop still lets go of held input after this, and then says so itself.
                if !core.stop_is_pending() {
                    let _ = app.emit("playback:state", status);
                }
                if let Err(error) = result {
                    let stopped = stopped.load(Ordering::SeqCst)
                        || generation_now.load(Ordering::SeqCst) != expected_generation;
                    // A stop that was asked for is no error.
                    if !(stopped && crate::mac_words::is_plain_stop(&error)) {
                        let _ = app.emit("error", crate::mac_words::run_error(error));
                    }
                }
            })
            .map_err(|error| format!("failed to start Final Phase candidate playback: {error}"))?;
        owner.join = Some(join);
        Ok(status)
    }

    pub(crate) fn toggle_pause(&self) -> Result<PlaybackStatus, String> {
        let mut owner = self.inner.playback_owner.lock();
        let paused = match owner.status.state {
            PlaybackState::Running | PlaybackState::Waiting => true,
            PlaybackState::Paused => false,
            _ => return Err("Final Phase candidate playback is not running".into()),
        };
        owner.paused.store(paused, Ordering::SeqCst);
        owner.pause_epoch.fetch_add(1, Ordering::SeqCst);
        owner.status.state = if paused {
            PlaybackState::Paused
        } else {
            PlaybackState::Running
        };
        let status = owner.status.clone();
        let _ = self.inner.app.emit("playback:state", status.clone());
        Ok(status)
    }

    /// Shows whether the run waits because this app is in front.
    fn show_waiting(&self, waiting: bool) {
        let mut owner = self.inner.playback_owner.lock();
        owner.status.state = match owner.status.state {
            PlaybackState::Running if waiting => PlaybackState::Waiting,
            PlaybackState::Waiting if !waiting => PlaybackState::Running,
            _ => return,
        };
        let _ = self.inner.app.emit("playback:state", owner.status.clone());
    }

    pub(crate) fn stop_playback(&self) -> Result<PlaybackStatus, String> {
        // Before the cancellation, so that the worker leaves held input to this call.
        let _stopping = self.inner.playback.request_stop();
        self.inner
            .playback_owner
            .lock()
            .cancelled
            .store(true, Ordering::SeqCst);
        let cleanup = self.inner.playback.cancel_and_wait();
        let join = self.inner.playback_owner.lock().join.take();
        let join_result = join.map_or(Ok(()), |join| {
            join.join()
                .map_err(|_| "Final Phase candidate playback worker panicked".to_string())
        });
        let status = {
            let mut owner = self.inner.playback_owner.lock();
            owner.status = PlaybackStatus {
                state: PlaybackState::Idle,
                macro_id: None,
            };
            owner.status.clone()
        };
        let _ = self.inner.app.emit("playback:state", status.clone());
        cleanup.and(join_result)?;
        Ok(status)
    }

    pub(crate) fn retry_cleanup(&self) -> Result<(), String> {
        self.inner.playback.retry_cleanup()
    }

    pub(crate) fn start_recording(
        &self,
        profile: SchemaV2MacroProfile,
        capabilities: &PlatformCapabilitySnapshot,
        emergency_registered: bool,
    ) -> Result<FinalCandidateRecordingStatus, String> {
        profile.validate()?;
        if profile.platform != MacroPlatform::Macos {
            return Err(
                "Final Phase candidate recording requires a macOS schema-v2 profile".into(),
            );
        }
        if !self.playback_is_idle() {
            return Err("stop Final Phase candidate playback before recording".into());
        }
        require_recording_preflight(capabilities, emergency_registered)?;

        let mut owner = self.inner.recording_owner.lock();
        if owner.recorder.is_some() {
            return Err("Final Phase candidate recording is already active or retained".into());
        }

        let topology = platform::current_display_topology_for_native_test()?;
        let own_window_ids: HashSet<u32> = platform::current_own_window_ids_for_final_candidate()?;
        self.set_app_frontmost(platform::current_app_active_for_final_candidate());
        let adapter = NativeSessionEventTapAdapter::new(
            topology,
            std::process::id(),
            Arc::new(own_window_ids),
            self.inner.app_frontmost.clone(),
        )
        .with_target_window(self.selected_window(&profile));
        let recorder = NativeRecorder::new(
            adapter,
            self.inner.emergency_generation.clone(),
            std::process::id(),
        );
        let (interruption, receiver) = RecordingInterruptionRuntime::channel();
        let session_id = recorder.start(
            profile.id.clone(),
            None,
            crate::macos_recording::CapturePreflight {
                emergency_registered,
                input_monitoring_granted: true,
                secure_input_clear: true,
                gui_session_active: true,
                playback_active: false,
                emergency_epoch: self.inner.emergency_generation.load(Ordering::SeqCst),
            },
            interruption,
        )?;
        let signal = self.inner.safety_stop.clone();
        if let Err(error) = self
            .inner
            .recording_interruptions
            .start(receiver, move |reason| {
                signal.signal_recording_discontinuity(reason)
            })
        {
            let cleanup = recorder.discard().err();
            return Err(cleanup.map_or(error.clone(), |cleanup| format!("{error}; {cleanup}")));
        }
        owner.recorder = Some(recorder);
        owner.profile = Some(profile);
        owner.session_id = Some(session_id);
        owner.draft_retained = false;
        drop(owner);
        self.emit_recording_status()
    }

    pub(crate) fn finish_recording(
        &self,
        expected_session_id: &str,
    ) -> Result<FinalCandidateRecordingStatus, String> {
        let mut owner = self.inner.recording_owner.lock();
        if owner.session_id.as_deref() != Some(expected_session_id) {
            return Err("Final Phase candidate recording session changed".into());
        }
        let profile_id = owner
            .profile
            .as_ref()
            .map(|profile| profile.id.clone())
            .ok_or_else(|| "Final Phase candidate recording profile is unavailable".to_string())?;
        let recorder = owner
            .recorder
            .as_ref()
            .ok_or_else(|| "Final Phase candidate recorder is unavailable".to_string())?;
        // A safety stop already put the steps of a retained recording into the profile.
        let steps = if owner.draft_retained {
            None
        } else {
            let mut steps = recorder.capture_for_finalization(&profile_id, expected_session_id)?;
            if let Some(index) = recorder.trailing_click() {
                steps.truncate(index);
            }
            Some(recording_tail::without_app_switch(steps))
        };
        recorder.complete_finalization()?;
        if let (Some(profile), Some(steps)) = (owner.profile.as_mut(), steps) {
            profile.steps = steps;
        }
        owner.recorder = None;
        owner.session_id = None;
        owner.draft_retained = false;
        drop(owner);
        recording_status_after_cleanup(
            self.inner.recording_interruptions.stop_and_wait(),
            self.emit_recording_status(),
        )
    }

    pub(crate) fn discard_recording(&self) -> Result<FinalCandidateRecordingStatus, String> {
        let mut owner = self.inner.recording_owner.lock();
        if let Some(recorder) = owner.recorder.as_ref() {
            recorder.discard()?;
        }
        owner.recorder = None;
        owner.profile = None;
        owner.session_id = None;
        owner.draft_retained = false;
        drop(owner);
        recording_status_after_cleanup(
            self.inner.recording_interruptions.stop_and_wait(),
            self.emit_recording_status(),
        )
    }

    pub(crate) fn recording_status(&self) -> Result<FinalCandidateRecordingStatus, String> {
        let owner = self.inner.recording_owner.lock();
        let steps = match (owner.recorder.as_ref(), owner.session_id.as_deref()) {
            (Some(recorder), Some(session_id)) => recorder.preview_steps(session_id)?,
            _ => owner
                .profile
                .as_ref()
                .map(|profile| profile.steps.clone())
                .unwrap_or_default(),
        };
        Ok(FinalCandidateRecordingStatus {
            active: owner
                .recorder
                .as_ref()
                .is_some_and(|recorder| recorder.is_active() && !owner.draft_retained),
            draft_retained: owner.draft_retained,
            session_id: owner.session_id.clone(),
            macro_profile: owner.profile.clone(),
            steps,
        })
    }

    /// Drops the copy of a finished recording once its macro is saved or deleted,
    /// so it cannot come back as an unsaved draft.
    pub(crate) fn forget_finished_recording(&self, macro_id: &str) {
        let mut owner = self.inner.recording_owner.lock();
        if owner.recorder.is_none()
            && owner
                .profile
                .as_ref()
                .is_some_and(|profile| profile.id == macro_id)
        {
            owner.profile = None;
        }
    }

    pub(crate) fn recording_is_owned(&self) -> bool {
        self.inner.recording_owner.lock().recorder.is_some()
    }

    /// The window number of the chosen window, if the user chose it since the app
    /// started. A saved macro names a window that may be gone.
    fn selected_window(&self, profile: &SchemaV2MacroProfile) -> Option<u32> {
        let SchemaV2TargetSpec::Window { target } = &profile.target else {
            return None;
        };
        let SchemaV2WindowTarget::Macos { window_id, .. } = target else {
            return None;
        };
        self.inner
            .environment
            .revalidate_target(target.clone())
            .is_ok()
            .then_some(*window_id)
    }

    /// Ends a recording with the stop keys and keeps it, without those keys, as if
    /// the user had pressed Stop. Returns whether there was one.
    pub(crate) fn finish_recording_with_stop_keys(&self) -> Result<bool, String> {
        let mut owner = self.inner.recording_owner.lock();
        if owner.draft_retained {
            // It had already ended, and still waits for the user to keep or discard it.
            return Ok(true);
        }
        let (Some(recorder), Some(profile), Some(session_id)) = (
            owner.recorder.as_ref(),
            owner.profile.as_ref(),
            owner.session_id.as_ref(),
        ) else {
            return Ok(false);
        };
        let steps = recorder.capture_for_finalization(&profile.id, session_id)?;
        recorder.complete_finalization()?;
        if let Some(profile) = owner.profile.as_mut() {
            profile.steps = recording_tail::without_mac_stop_keys(steps);
        }
        owner.recorder = None;
        owner.session_id = None;
        drop(owner);
        recording_status_after_cleanup(
            self.inner.recording_interruptions.stop_and_wait(),
            self.emit_recording_status(),
        )?;
        Ok(true)
    }

    pub(crate) fn stop_recording_for_safety(
        &self,
        retain_draft: bool,
    ) -> Result<(bool, bool), String> {
        let mut owner = self.inner.recording_owner.lock();
        let Some(recorder) = owner.recorder.as_ref() else {
            return Ok((false, false));
        };
        if retain_draft {
            let profile_id = owner
                .profile
                .as_ref()
                .map(|profile| profile.id.clone())
                .ok_or_else(|| {
                    "Final Phase candidate recording profile is unavailable".to_string()
                })?;
            let session_id = owner.session_id.clone().ok_or_else(|| {
                "Final Phase candidate recording session is unavailable".to_string()
            })?;
            let capture = recorder.capture_for_finalization(&profile_id, &session_id);
            let retained = recorder.has_retained_draft();
            let captured_steps = match &capture {
                Ok(steps) => Some(steps.clone()),
                Err(_) if retained => Some(recorder.preview_steps(&session_id)?),
                Err(_) => None,
            };
            if let Some(steps) = captured_steps {
                if let Some(profile) = owner.profile.as_mut() {
                    profile.steps = steps;
                }
            }
            owner.draft_retained = retained;
            drop(owner);
            let _ = self.inner.recording_interruptions.stop_and_wait();
            let _ = self.emit_recording_status();
            if retained {
                Ok((false, true))
            } else {
                capture.map(|_| (false, false))
            }
        } else {
            recorder.discard()?;
            owner.recorder = None;
            owner.profile = None;
            owner.session_id = None;
            owner.draft_retained = false;
            drop(owner);
            let _ = self.inner.recording_interruptions.stop_and_wait();
            let _ = self.emit_recording_status();
            Ok((true, false))
        }
    }

    pub(crate) fn begin_shutdown(&self) {
        self.inner.playback.begin_shutdown();
    }

    pub(crate) fn shutdown(&self) -> Result<(), String> {
        let playback = self.inner.playback.shutdown();
        let join = self.inner.playback_owner.lock().join.take();
        let join = join.map_or(Ok(()), |join| {
            join.join()
                .map_err(|_| "Final Phase candidate playback worker panicked".to_string())
        });
        let recording = {
            let owner = self.inner.recording_owner.lock();
            owner
                .recorder
                .as_ref()
                .map_or(Ok(()), NativeRecorder::shutdown)
        };
        let interruptions = self.inner.recording_interruptions.stop_and_wait();
        playback.and(join).and(recording).and(interruptions)
    }

    fn emit_recording_status(&self) -> Result<FinalCandidateRecordingStatus, String> {
        let status = self.recording_status()?;
        self.inner
            .app
            .emit("final-candidate:recording-state", status.clone())
            .map_err(|error| error.to_string())?;
        Ok(status)
    }
}

fn recording_status_after_cleanup(
    cleanup: Result<(), String>,
    status: Result<FinalCandidateRecordingStatus, String>,
) -> Result<FinalCandidateRecordingStatus, String> {
    match (cleanup, status) {
        (Ok(()), Ok(status)) => Ok(status),
        (Err(error), Ok(_)) | (Ok(()), Err(error)) => Err(error),
        (Err(cleanup), Err(status)) => Err(format!("{cleanup}; {status}")),
    }
}

fn require_recording_preflight(
    capabilities: &PlatformCapabilitySnapshot,
    emergency_registered: bool,
) -> Result<(), String> {
    if !emergency_registered {
        return Err("the emergency stop hotkey is unavailable".into());
    }
    if capabilities.recording.state != PermissionCapabilityState::Available {
        return Err(capabilities
            .recording
            .detail
            .clone()
            .unwrap_or_else(|| "Input Monitoring permission is not granted".into()));
    }
    if capabilities.secure_input.state != SecureInputState::Clear {
        return Err(capabilities
            .secure_input
            .detail
            .clone()
            .unwrap_or_else(|| "Secure Input is not clear".into()));
    }
    if capabilities.user_session.state != UserSessionState::Active {
        return Err(capabilities
            .user_session
            .detail
            .clone()
            .unwrap_or_else(|| "the active user session is unavailable".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idle_recording_status() -> FinalCandidateRecordingStatus {
        FinalCandidateRecordingStatus {
            active: false,
            draft_retained: false,
            session_id: None,
            macro_profile: None,
            steps: Vec::new(),
        }
    }

    #[test]
    fn gate_keeps_global_and_storage_activation_disabled() {
        let gate = FinalCandidateGateState::enabled();
        let expected_gate = if option_env!("AMC_MACOS_BUILD_CLASS") == Some("final-candidate") {
            "macos-final-candidate"
        } else {
            "macos-local-development"
        };
        assert!(gate.enabled);
        assert_eq!(gate.gate, expected_gate);
        assert!(gate.native_recording);
        assert!(gate.selected_window_playback);
        assert!(!gate.global_playback);
        assert!(!gate.storage_activation);
    }

    #[test]
    fn recording_status_is_emitted_even_when_interruption_cleanup_fails() {
        let result = recording_status_after_cleanup(
            Err("interruption cleanup failed".into()),
            Ok(idle_recording_status()),
        );
        assert_eq!(result.unwrap_err(), "interruption cleanup failed");

        let combined = recording_status_after_cleanup(
            Err("cleanup failed".into()),
            Err("status failed".into()),
        );
        assert_eq!(combined.unwrap_err(), "cleanup failed; status failed");
    }
}
