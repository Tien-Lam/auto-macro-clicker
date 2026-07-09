use auto_macro_clicker_lib::model::{MacroProfile, PlaybackConfig, TimingMode};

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
