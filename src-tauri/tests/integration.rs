use auto_macro_clicker_lib::model::{
    EmergencyStopHotkeyStatus, EmergencyStopStatus, MacroProfile, PlaybackConfig, PlaybackState,
    PlaybackStatus, TimingMode,
};

#[test]
fn macro_profile_serializes_with_playback_defaults() {
    let macro_profile = MacroProfile::empty("Integration smoke");
    let raw = serde_json::to_string(&macro_profile).expect("serialize macro profile");

    assert!(raw.contains("Integration smoke"));
    assert!(raw.contains("repeatCount"));
    assert!(raw.contains("timingMode"));
}

#[test]
fn playback_config_round_trips_fixed_timing() {
    let config = PlaybackConfig {
        repeat_count: Some(3),
        duration_ms: Some(2_000),
        initial_delay_ms: 100,
        repeat_delay_ms: 250,
        timing_mode: TimingMode::Fixed,
        fixed_step_delay_ms: 50,
    };

    let raw = serde_json::to_string(&config).expect("serialize playback config");
    let parsed: PlaybackConfig = serde_json::from_str(&raw).expect("deserialize playback config");

    assert_eq!(parsed.repeat_count, Some(3));
    assert_eq!(parsed.duration_ms, Some(2_000));
    assert_eq!(parsed.timing_mode, TimingMode::Fixed);
}

#[test]
fn emergency_stop_status_serializes_for_frontend_events() {
    let status = EmergencyStopStatus {
        hotkey: "Ctrl+Alt+Esc".into(),
        recording_stopped: true,
        playback: PlaybackStatus {
            state: PlaybackState::Stopping,
            macro_id: Some("macro-1".into()),
        },
    };

    let raw = serde_json::to_string(&status).expect("serialize emergency stop status");

    assert!(raw.contains("recordingStopped"));
    assert!(raw.contains("Ctrl+Alt+Esc"));
    assert!(raw.contains("macro-1"));
}

#[test]
fn emergency_stop_hotkey_status_serializes_registration_state() {
    let status = EmergencyStopHotkeyStatus {
        hotkey: "Ctrl+Alt+Esc".into(),
        registered: false,
        error: Some("already registered by another process".into()),
    };

    let raw = serde_json::to_string(&status).expect("serialize hotkey status");

    assert!(raw.contains("registered"));
    assert!(raw.contains("already registered"));
}
