use auto_macro_clicker_lib::model::{
    EmergencyStopHotkeyStatus, EmergencyStopStatus, HotkeyRegistrationStatus, InputStep,
    MacroProfile, MouseButton, PlaybackConfig, PlaybackState, PlaybackStatus, TargetSpec,
    TimingMode, TriggerFired, UNVERSIONED_LEGACY_SCHEMA_VERSION,
};

#[test]
fn macro_profile_serializes_with_playback_defaults() {
    let macro_profile = MacroProfile::empty("Integration smoke");
    let raw = serde_json::to_string(&macro_profile).expect("serialize macro profile");

    assert!(raw.contains("Integration smoke"));
    assert!(raw.contains("schemaVersion"));
    assert!(raw.contains("repeatCount"));
    assert!(raw.contains("timingMode"));
}

#[test]
fn legacy_macro_profile_without_schema_version_defaults_to_legacy_v1() {
    let raw = r#"{
        "id": "legacy-1",
        "name": "Legacy macro",
        "target": { "kind": "global" },
        "trigger": { "kind": "manual" },
        "playback": {
            "repeatCount": 1,
            "durationMs": null,
            "initialDelayMs": 0,
            "repeatDelayMs": 250,
            "timingMode": "recorded",
            "fixedStepDelayMs": 40
        },
        "steps": [],
        "notes": "",
        "createdAt": "2026-01-01T00:00:00Z",
        "updatedAt": "2026-01-01T00:00:00Z"
    }"#;

    let parsed: MacroProfile = serde_json::from_str(raw).expect("deserialize legacy macro");

    assert_eq!(parsed.schema_version, UNVERSIONED_LEGACY_SCHEMA_VERSION);
    assert_eq!(UNVERSIONED_LEGACY_SCHEMA_VERSION, 1);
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
fn window_targets_and_input_steps_use_documented_camel_case_json() {
    let raw = r#"{
        "schemaVersion": 1,
        "id": "window-target-1",
        "name": "Window target",
        "target": {
            "kind": "window",
            "hwnd": 12345,
            "processId": 6789,
            "exeName": "notepad.exe",
            "exePath": "C:\\\\Windows\\\\System32\\\\notepad.exe",
            "processStartedAt": "133700000000000001",
            "title": "Untitled - Notepad"
        },
        "trigger": { "kind": "manual" },
        "playback": {
            "repeatCount": 1,
            "durationMs": null,
            "initialDelayMs": 0,
            "repeatDelayMs": 250,
            "timingMode": "fixed",
            "fixedStepDelayMs": 40
        },
        "steps": [
            {
                "type": "keyDown",
                "id": "key-down-1",
                "enabled": true,
                "delayMs": 12,
                "vk": 65,
                "scanCode": 30,
                "extended": true,
                "label": "A"
            },
            {
                "type": "mouseDown",
                "id": "mouse-down-1",
                "enabled": true,
                "delayMs": 34,
                "button": "left",
                "x": 100,
                "y": 200
            },
            {
                "type": "wait",
                "id": "wait-1",
                "enabled": true,
                "delayMs": 56,
                "durationMs": 789
            }
        ],
        "notes": "",
        "createdAt": "2026-01-01T00:00:00Z",
        "updatedAt": "2026-01-01T00:00:00Z"
    }"#;

    let parsed: MacroProfile = serde_json::from_str(raw).expect("deserialize camelCase macro");

    assert!(matches!(
        parsed.target,
        TargetSpec::Window {
            process_id: 6789,
            ..
        }
    ));
    assert!(matches!(
        parsed.steps.first(),
        Some(InputStep::KeyDown {
            delay_ms: 12,
            scan_code: 30,
            extended: true,
            ..
        })
    ));
    assert!(matches!(
        parsed.steps.get(1),
        Some(InputStep::MouseDown {
            button: MouseButton::Left,
            delay_ms: 34,
            x: 100,
            y: 200,
            ..
        })
    ));
    assert!(matches!(
        parsed.steps.get(2),
        Some(InputStep::Wait {
            delay_ms: 56,
            duration_ms: 789,
            ..
        })
    ));

    let serialized = serde_json::to_string(&parsed).expect("serialize camelCase macro");
    assert!(serialized.contains("\"processId\""));
    assert!(serialized.contains("\"exeName\""));
    assert!(serialized.contains("\"exePath\""));
    assert!(serialized.contains("\"processStartedAt\""));
    assert!(serialized.contains("\"delayMs\""));
    assert!(serialized.contains("\"scanCode\""));
    assert!(serialized.contains("\"durationMs\""));
    assert!(!serialized.contains("process_id"));
    assert!(!serialized.contains("scan_code"));
    assert!(!serialized.contains("delay_ms"));
}

#[test]
fn legacy_backend_snake_case_window_targets_and_steps_still_load() {
    let raw = r#"[
        {
            "schemaVersion": 1,
            "id": "legacy-backend-1",
            "name": "Legacy backend stored macro",
            "target": {
                "kind": "window",
                "hwnd": 12345,
                "process_id": 6789,
                "exe_name": "notepad.exe",
                "title": "Untitled - Notepad"
            },
            "trigger": { "kind": "manual" },
            "playback": {
                "repeatCount": 1,
                "durationMs": null,
                "initialDelayMs": 0,
                "repeatDelayMs": 250,
                "timingMode": "fixed",
                "fixedStepDelayMs": 40
            },
            "steps": [
                {
                    "type": "keyDown",
                    "id": "key-down-1",
                    "enabled": true,
                    "delay_ms": 12,
                    "vk": 65,
                    "scan_code": 30,
                    "label": "A"
                },
                {
                    "type": "wait",
                    "id": "wait-1",
                    "enabled": true,
                    "delay_ms": 56,
                    "duration_ms": 789
                }
            ],
            "notes": "",
            "createdAt": "2026-01-01T00:00:00Z",
            "updatedAt": "2026-01-01T00:00:00Z"
        }
    ]"#;

    let parsed: Vec<MacroProfile> =
        serde_json::from_str(raw).expect("deserialize legacy snake_case backend macro file");
    let macro_profile = parsed.first().expect("one macro");

    assert!(matches!(
        macro_profile.target,
        TargetSpec::Window {
            process_id: 6789,
            ..
        }
    ));
    assert!(matches!(
        macro_profile.steps.first(),
        Some(InputStep::KeyDown {
            delay_ms: 12,
            scan_code: 30,
            extended: false,
            ..
        })
    ));
    assert!(matches!(
        macro_profile.steps.get(1),
        Some(InputStep::Wait {
            delay_ms: 56,
            duration_ms: 789,
            ..
        })
    ));

    let serialized = serde_json::to_string(macro_profile).expect("serialize migrated macro");
    assert!(serialized.contains("\"processId\""));
    assert!(serialized.contains("\"exeName\""));
    assert!(serialized.contains("\"extended\":false"));
    assert!(serialized.contains("\"delayMs\""));
    assert!(serialized.contains("\"scanCode\""));
    assert!(serialized.contains("\"durationMs\""));
    assert!(!serialized.contains("process_id"));
    assert!(!serialized.contains("exe_name"));
    assert!(!serialized.contains("delay_ms"));
    assert!(!serialized.contains("scan_code"));
    assert!(!serialized.contains("duration_ms"));
}

#[test]
fn emergency_stop_status_serializes_for_frontend_events() {
    let status = EmergencyStopStatus {
        hotkey: "Ctrl+Alt+Esc".into(),
        generation: 4,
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
        generation: 4,
        registered: false,
        error: Some("already registered by another process".into()),
    };

    let raw = serde_json::to_string(&status).expect("serialize hotkey status");

    assert!(raw.contains("registered"));
    assert!(raw.contains("already registered"));
}

#[test]
fn macro_hotkey_status_serializes_for_startup_health_query() {
    let status = HotkeyRegistrationStatus {
        macro_id: "macro-1".into(),
        combo: "Ctrl+Alt+P".into(),
        registered: false,
        error: Some("already registered".into()),
    };

    let raw = serde_json::to_string(&status).expect("serialize macro hotkey status");
    assert!(raw.contains("\"macroId\":\"macro-1\""));
    assert!(raw.contains("already registered"));
}

#[test]
fn trigger_event_serializes_creation_generation() {
    let fired = TriggerFired {
        macro_id: "macro-1".into(),
        source: "hotkey:Ctrl+Alt+P".into(),
        generation: 7,
    };

    let raw = serde_json::to_string(&fired).expect("serialize trigger event");
    assert!(raw.contains("\"generation\":7"));
    assert!(raw.contains("\"macroId\":\"macro-1\""));
}
