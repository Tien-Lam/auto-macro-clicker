use auto_macro_clicker_lib::model::{
    CapabilityRequestAttempts, CapabilityRequestKind, CapabilityStatus, EmergencyStopHotkeyStatus,
    EmergencyStopStatus, GamepadAvailability, GamepadInfo, GamepadRegistrationStatus,
    GamepadStatus, HotkeyCapabilityState, HotkeyRegistrationStatus, InputCleanupState, InputStep,
    MacosTargetIdentity, MacosTargetPlatform, MacroProfile, MouseButton, PermissionCapabilityState,
    PlatformCapabilitySnapshot, PlatformSafetyStopStatus, PlaybackConfig, PlaybackState,
    PlaybackStatus, RecordingEdit, RecordingEvent, RecordingStatus, RuntimePlatform, ScheduleSkip,
    ScheduleStatus, SecureInputState, TargetSelectionFailureKind, TargetSelectionOutcome,
    TargetSpec, TargetWindow, TimingMode, TriggerFired, TriggerHealthStatus, TriggerMode,
    TriggerSchedule, TriggerSpec, UserSessionState, UNVERSIONED_LEGACY_SCHEMA_VERSION,
};
use auto_macro_clicker_lib::timestamp::UtcTimestamp;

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
fn platform_capability_snapshot_is_typed_and_rejects_unknown_states() {
    let snapshot = PlatformCapabilitySnapshot {
        revision: 7,
        platform: RuntimePlatform::Macos,
        recording: CapabilityStatus::new(PermissionCapabilityState::Available, None),
        input_posting: CapabilityStatus::new(PermissionCapabilityState::NotGranted, None),
        target_control: CapabilityStatus::new(PermissionCapabilityState::Error, Some("AX".into())),
        hotkeys: CapabilityStatus::new(HotkeyCapabilityState::Unavailable, None),
        secure_input: CapabilityStatus::new(SecureInputState::Unknown, None),
        user_session: CapabilityStatus::new(UserSessionState::Inactive, None),
        input_cleanup: CapabilityStatus::new(
            InputCleanupState::Unverified,
            Some("cleanup receipt missing".into()),
        ),
        request_attempts: CapabilityRequestAttempts {
            recording: false,
            input_posting: true,
            target_control: false,
        },
    };
    let value = serde_json::to_value(&snapshot).expect("serialize capability snapshot");

    assert_eq!(value["recording"]["state"], "available");
    assert_eq!(value["inputPosting"]["state"], "notGranted");
    assert_eq!(value["secureInput"]["state"], "unknown");
    assert_eq!(value["platform"], "macos");
    assert_eq!(value["inputCleanup"]["state"], "unverified");
    assert_eq!(value["requestAttempts"]["inputPosting"], true);

    let mut unknown = value.clone();
    unknown["recording"]["state"] = serde_json::json!("futureAuthorizationState");
    assert!(serde_json::from_value::<PlatformCapabilitySnapshot>(unknown).is_err());

    let mut extra = value;
    extra["requestAttempts"]["promptSucceeded"] = serde_json::json!(true);
    assert!(serde_json::from_value::<PlatformCapabilitySnapshot>(extra).is_err());
    assert!(serde_json::from_str::<CapabilityRequestKind>("\"futurePermission\"").is_err());
}

#[test]
fn target_selection_outcome_has_a_closed_tagged_contract() {
    let selected = TargetSelectionOutcome::Selected {
        platform: MacosTargetPlatform::Macos,
        selection_id:
            "macos-target:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".into(),
        label: "Editor · Draft".into(),
        target: MacosTargetIdentity {
            platform: MacosTargetPlatform::Macos,
            window_id: 42,
            process_id: 31337,
            bundle_id: "com.example.Editor".into(),
            executable_path: "/Applications/Editor.app/Contents/MacOS/Editor".into(),
            process_started_at: "2026-09-14T00:00:00Z".into(),
            user_session_id: "session-1".into(),
            title: "Draft".into(),
        },
    };
    let rejected = TargetSelectionOutcome::Rejected {
        reason: TargetSelectionFailureKind::StaleTarget,
        detail: "target identity changed".into(),
    };

    assert_eq!(
        serde_json::to_value(&selected).unwrap()["status"],
        "selected"
    );
    assert_eq!(
        serde_json::to_value(&selected).unwrap()["target"]["platform"],
        "macos"
    );
    assert_eq!(
        serde_json::to_value(rejected).unwrap(),
        serde_json::json!({
            "status": "rejected",
            "reason": "staleTarget",
            "detail": "target identity changed"
        })
    );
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
        ..PlaybackConfig::default()
    };

    let raw = serde_json::to_string(&config).expect("serialize playback config");
    let parsed: PlaybackConfig = serde_json::from_str(&raw).expect("deserialize playback config");

    assert_eq!(parsed.repeat_count, Some(3));
    assert_eq!(parsed.duration_ms, Some(2_000));
    assert_eq!(parsed.timing_mode, TimingMode::Fixed);
}

#[test]
fn optional_run_settings_are_written_only_when_set() {
    let version_1_1_0 = r#"{"repeatCount":1,"durationMs":null,"initialDelayMs":0,"repeatDelayMs":0,"timingMode":"recorded","fixedStepDelayMs":40}"#;
    let parsed: PlaybackConfig = serde_json::from_str(version_1_1_0).expect("1.1.0 playback");
    assert!(!parsed.run_until_stopped && !parsed.use_current_position);
    assert_eq!(serde_json::to_string(&parsed).unwrap(), version_1_1_0);

    let with_settings = version_1_1_0.replace(
        '}',
        r#","runUntilStopped":true,"useCurrentPosition":true,"randomDelayMs":200,"randomRadiusPx":5}"#,
    );
    let parsed: PlaybackConfig = serde_json::from_str(&with_settings).expect("run settings");
    assert!(parsed.run_until_stopped && parsed.use_current_position);
    assert_eq!(parsed.random_delay_ms, Some(200));
    assert_eq!(parsed.random_radius_px, Some(5));
    assert_eq!(serde_json::to_string(&parsed).unwrap(), with_settings);

    for unsupported in [
        r#","runUntilStopped":1}"#,
        r#","randomDelayMs":-1}"#,
        r#","randomRadiusPx":1.5}"#,
        r#","randomSeed":1}"#,
    ] {
        let raw = version_1_1_0.replace('}', unsupported);
        assert!(
            serde_json::from_str::<PlaybackConfig>(&raw).is_err(),
            "{raw}"
        );
    }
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
        recording_draft_retained: true,
        trigger_restoration_error: Some("persisted triggers could not be restored".into()),
        playback: PlaybackStatus {
            state: PlaybackState::Stopping,
            macro_id: Some("macro-1".into()),
        },
    };

    let raw = serde_json::to_string(&status).expect("serialize emergency stop status");

    assert!(raw.contains("recordingStopped"));
    assert!(raw.contains("triggerRestorationError"));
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
fn gamepad_status_serializes_retained_health_and_binding_failures() {
    let status = GamepadStatus {
        revision: 4,
        availability: GamepadAvailability::Unavailable,
        error: Some("driver initialization failed".into()),
        restart_required: true,
        devices: Vec::new(),
        registrations: vec![GamepadRegistrationStatus {
            macro_id: "macro-1".into(),
            device: None,
            button: "South".into(),
            registered: false,
            error: Some("driver initialization failed".into()),
        }],
    };

    let raw = serde_json::to_string(&status).expect("serialize gamepad status");
    assert!(raw.contains("\"availability\":\"unavailable\""));
    assert!(raw.contains("\"revision\":4"));
    assert!(raw.contains("\"restartRequired\":true"));
    assert!(raw.contains("\"macroId\":\"macro-1\""));
}

#[test]
fn recording_status_serializes_the_backend_owned_draft() {
    let mut draft = MacroProfile::empty("Unsaved recording draft");
    draft.notes = "renderer reload must retain this".into();
    let status = RecordingStatus {
        interrupted_reason: None,
        active: true,
        macro_id: Some(draft.id.clone()),
        macro_profile: Some(draft),
        session_id: Some("recording-session-1".into()),
        steps: vec![InputStep::Wait {
            id: "preview-wait".into(),
            enabled: true,
            delay_ms: 10,
            duration_ms: 25,
        }],
        edit: None,
    };

    let raw = serde_json::to_string(&status).expect("serialize recording status");
    assert!(raw.contains("\"active\":true"));
    assert!(raw.contains("\"macroProfile\""));
    assert!(raw.contains("renderer reload must retain this"));
    assert!(raw.contains("\"sessionId\":\"recording-session-1\""));
    assert!(raw.contains("\"steps\":[{\"type\":\"wait\""));
}

#[test]
fn recording_preview_event_serializes_capture_session() {
    let event = RecordingEvent {
        session_id: "recording-session-1".into(),
        step: InputStep::Wait {
            id: "step-1".into(),
            enabled: true,
            delay_ms: 0,
            duration_ms: 10,
        },
    };

    let raw = serde_json::to_string(&event).expect("serialize recording event");
    assert!(raw.contains("\"sessionId\":\"recording-session-1\""));
    assert!(raw.contains("\"step\""));
}

#[test]
fn trigger_event_serializes_creation_generation() {
    let fired = TriggerFired {
        macro_id: "macro-1".into(),
        source: "hotkey:Ctrl+Alt+P".into(),
        generation: 7,
        trigger_revision: 12,
        trigger_run: None,
    };

    let raw = serde_json::to_string(&fired).expect("serialize trigger event");
    assert!(raw.contains("\"generation\":7"));
    assert!(raw.contains("\"triggerRevision\":12"));
    assert!(!raw.contains("triggerRun"));
    assert!(raw.contains("\"macroId\":\"macro-1\""));
}

#[test]
fn trigger_modes_and_schedules_refuse_unknown_or_empty_behavior() {
    for raw in [
        r#"{"kind":"hotkey","combo":"F6","mode":"start"}"#,
        r#"{"kind":"hotkey","combo":"F6","mode":null}"#,
        r#"{"kind":"gamepadButton","device":null,"button":"South","mode":"Hold"}"#,
        r#"{"kind":"schedule"}"#,
        r#"{"kind":"schedule","schedule":{"kind":"weekly","time":"09:30"}}"#,
        r#"{"kind":"schedule","schedule":{"kind":"every","intervalMs":1000,"time":"09:30"}}"#,
        r#"{"kind":"schedule","schedule":{"kind":"daily","time":"09:30"},"mode":"hold"}"#,
    ] {
        assert!(serde_json::from_str::<TriggerSpec>(raw).is_err(), "{raw}");
    }
}

#[test]
fn trigger_health_serializes_fail_closed_state() {
    let status = TriggerHealthStatus {
        revision: 13,
        dispatch_enabled: false,
        error: Some("persisted trigger restoration failed".into()),
    };

    let raw = serde_json::to_string(&status).expect("serialize trigger health");
    assert!(raw.contains("\"revision\":13"));
    assert!(raw.contains("\"dispatchEnabled\":false"));
    assert!(raw.contains("persisted trigger restoration failed"));
}

#[test]
fn windows_v1_ipc_status_and_event_shapes_match_the_shared_exact_fixture() {
    let boundary_profiles: Vec<MacroProfile> =
        serde_json::from_str(include_str!("fixtures/schema-v1-windows-boundaries.json"))
            .expect("parse shared Windows v1 profile boundary fixture");
    let boundary_profile = boundary_profiles
        .first()
        .expect("Windows v1 profile boundary fixture is non-empty")
        .clone();
    let expected_boundary_profiles: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/schema-v1-windows-boundaries.json"))
            .expect("parse shared Windows v1 profile boundary JSON");
    assert_eq!(
        serde_json::to_value(&boundary_profiles).expect("serialize Windows v1 boundary profiles"),
        expected_boundary_profiles,
        "the complete v1 profile, target, trigger, playback, and step wire shapes drifted"
    );

    let target_window = TargetWindow::Windows {
        hwnd: 4242,
        process_id: 31_337,
        exe_name: "notepad.exe".into(),
        exe_path: r"C:\Windows\System32\notepad.exe".into(),
        process_started_at: "133700000000000001".into(),
        title: "Compatibility target".into(),
    };
    let macos_target_window = TargetWindow::Macos {
        platform: MacosTargetPlatform::Macos,
        target_id: "macos-target:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
            .into(),
        label: "Editor · Window 1 · 1280×720 at 0,24".into(),
    };
    let recording_statuses = [
        RecordingStatus {
            interrupted_reason: None,
            active: true,
            macro_id: Some("macro-1".into()),
            macro_profile: None,
            session_id: Some("recording-session-1".into()),
            steps: vec![InputStep::Wait {
                id: "preview-wait".into(),
                enabled: true,
                delay_ms: 0,
                duration_ms: 25,
            }],
            edit: Some(RecordingEdit::ReplaceRange { start: 1, end: 2 }),
        },
        RecordingStatus {
            interrupted_reason: None,
            active: false,
            macro_id: None,
            macro_profile: Some(boundary_profile.clone()),
            session_id: None,
            steps: Vec::new(),
            edit: None,
        },
    ];
    let recording_events = boundary_profile
        .steps
        .iter()
        .cloned()
        .enumerate()
        .map(|(index, step)| RecordingEvent {
            session_id: format!("recording-session-{index}"),
            step,
        })
        .collect::<Vec<_>>();
    let playback_statuses = [
        PlaybackStatus {
            state: PlaybackState::Idle,
            macro_id: None,
        },
        PlaybackStatus {
            state: PlaybackState::Running,
            macro_id: Some("macro-1".into()),
        },
        PlaybackStatus {
            state: PlaybackState::Waiting,
            macro_id: Some("macro-1".into()),
        },
        PlaybackStatus {
            state: PlaybackState::Paused,
            macro_id: Some("macro-1".into()),
        },
        PlaybackStatus {
            state: PlaybackState::Stopping,
            macro_id: Some("macro-1".into()),
        },
    ];
    let trigger_fired = TriggerFired {
        macro_id: "macro-1".into(),
        source: "hotkey:Ctrl+Alt+P".into(),
        generation: 7,
        trigger_revision: 12,
        trigger_run: None,
    };
    let schedule_trigger_fired = TriggerFired {
        macro_id: "macro-1".into(),
        source: "schedule".into(),
        generation: 7,
        trigger_revision: 12,
        trigger_run: Some(3),
    };
    let schedule_statuses = [
        ScheduleStatus {
            revision: 0,
            paused: true,
            skips: vec![],
        },
        ScheduleStatus {
            revision: 1,
            paused: false,
            skips: vec![ScheduleSkip {
                macro_id: "macro-1".into(),
                reason: "another macro was running or starting".into(),
                skipped_at: UtcTimestamp::parse_rfc3339("2026-12-23T09:30:00Z").unwrap(),
            }],
        },
    ];
    let emergency_stop_status = EmergencyStopStatus {
        hotkey: "Ctrl+Alt+Esc".into(),
        generation: 8,
        recording_stopped: true,
        recording_draft_retained: true,
        trigger_restoration_error: None,
        playback: PlaybackStatus {
            state: PlaybackState::Stopping,
            macro_id: Some("macro-1".into()),
        },
    };
    let platform_safety_stop_status = PlatformSafetyStopStatus {
        reason: "the active GUI session resigned".into(),
        generation: 9,
        recording_stopped: true,
        recording_draft_retained: false,
        trigger_restoration_error: None,
        playback: PlaybackStatus {
            state: PlaybackState::Stopping,
            macro_id: Some("macro-1".into()),
        },
    };
    let emergency_stop_hotkey_statuses = [
        EmergencyStopHotkeyStatus {
            hotkey: "Ctrl+Alt+Esc".into(),
            generation: 7,
            registered: true,
            error: None,
        },
        EmergencyStopHotkeyStatus {
            hotkey: "Ctrl+Alt+Esc".into(),
            generation: 8,
            registered: false,
            error: Some("already registered by another process".into()),
        },
    ];
    let hotkey_registration_statuses = [
        HotkeyRegistrationStatus {
            macro_id: "macro-1".into(),
            combo: "Ctrl+Alt+P".into(),
            registered: true,
            error: None,
        },
        HotkeyRegistrationStatus {
            macro_id: "macro-2".into(),
            combo: "Shift+Win+F12".into(),
            registered: false,
            error: Some("already registered".into()),
        },
    ];
    let gamepad_status = GamepadStatus {
        revision: 4,
        availability: GamepadAvailability::Available,
        error: None,
        restart_required: false,
        devices: vec![GamepadInfo {
            id: "GamepadId(0)".into(),
            name: "Compatibility controller".into(),
            power: None,
        }],
        registrations: vec![GamepadRegistrationStatus {
            macro_id: "macro-3".into(),
            device: None,
            button: "South".into(),
            registered: true,
            error: None,
        }],
    };
    let trigger_health_statuses = [
        TriggerHealthStatus {
            revision: 12,
            dispatch_enabled: true,
            error: None,
        },
        TriggerHealthStatus {
            revision: 13,
            dispatch_enabled: false,
            error: Some("persisted trigger restoration failed".into()),
        },
    ];
    let platform_capabilities = PlatformCapabilitySnapshot {
        revision: 9,
        platform: RuntimePlatform::Windows,
        recording: CapabilityStatus::new(PermissionCapabilityState::Available, None),
        input_posting: CapabilityStatus::new(PermissionCapabilityState::Available, None),
        target_control: CapabilityStatus::new(PermissionCapabilityState::Available, None),
        hotkeys: CapabilityStatus::new(
            HotkeyCapabilityState::Unavailable,
            Some("reserved shortcut unavailable".into()),
        ),
        secure_input: CapabilityStatus::new(SecureInputState::Clear, None),
        user_session: CapabilityStatus::new(UserSessionState::Active, None),
        input_cleanup: CapabilityStatus::new(InputCleanupState::Verified, None),
        request_attempts: CapabilityRequestAttempts {
            recording: false,
            input_posting: true,
            target_control: false,
        },
    };
    let triggers = [
        TriggerSpec::Manual,
        TriggerSpec::Hotkey {
            combo: "Ctrl+Alt+P".into(),
            mode: None,
        },
        TriggerSpec::GamepadButton {
            device: None,
            button: "South".into(),
            mode: None,
        },
        TriggerSpec::Hotkey {
            combo: "F6".into(),
            mode: Some(TriggerMode::Toggle),
        },
        TriggerSpec::GamepadButton {
            device: None,
            button: "South".into(),
            mode: Some(TriggerMode::Hold),
        },
        TriggerSpec::Schedule {
            schedule: TriggerSchedule::Every {
                interval_ms: 60_000,
            },
        },
        TriggerSpec::Schedule {
            schedule: TriggerSchedule::Daily {
                time: "09:30".into(),
            },
        },
    ];
    let targets = [
        TargetSpec::Global,
        TargetSpec::Window {
            hwnd: 4242,
            process_id: 31_337,
            exe_name: "notepad.exe".into(),
            exe_path: r"C:\Windows\System32\notepad.exe".into(),
            process_started_at: "133700000000000001".into(),
            title: "Compatibility target".into(),
        },
    ];
    let playback_configs = [PlaybackConfig::default(), boundary_profile.playback.clone()];
    let recording_edits = [
        RecordingEdit::ReplaceAll,
        RecordingEdit::Insert { index: 3 },
        RecordingEdit::ReplaceRange { start: 1, end: 2 },
    ];
    let mouse_buttons = [
        MouseButton::Left,
        MouseButton::Right,
        MouseButton::Middle,
        MouseButton::X1,
        MouseButton::X2,
    ];
    let permission_capability_states = [
        PermissionCapabilityState::Available,
        PermissionCapabilityState::NotGranted,
        PermissionCapabilityState::Error,
    ];
    let hotkey_capability_states = [
        HotkeyCapabilityState::Available,
        HotkeyCapabilityState::Unavailable,
        HotkeyCapabilityState::Error,
    ];
    let secure_input_states = [
        SecureInputState::Clear,
        SecureInputState::Active,
        SecureInputState::Unknown,
        SecureInputState::Error,
    ];
    let user_session_states = [
        UserSessionState::Active,
        UserSessionState::Inactive,
        UserSessionState::Unknown,
        UserSessionState::Error,
    ];
    let runtime_platforms = [
        RuntimePlatform::Windows,
        RuntimePlatform::Macos,
        RuntimePlatform::Unsupported,
    ];
    let input_cleanup_states = [InputCleanupState::Verified, InputCleanupState::Unverified];
    let target_selection_failure_kinds = [
        TargetSelectionFailureKind::StaleTarget,
        TargetSelectionFailureKind::MissingTarget,
        TargetSelectionFailureKind::AmbiguousTarget,
        TargetSelectionFailureKind::FocusRefused,
        TargetSelectionFailureKind::PermissionLost,
        TargetSelectionFailureKind::ProtectedDestination,
        TargetSelectionFailureKind::Unsupported,
        TargetSelectionFailureKind::BackendError,
    ];
    let capability_request_kinds = [
        CapabilityRequestKind::Recording,
        CapabilityRequestKind::InputPosting,
        CapabilityRequestKind::TargetControl,
    ];
    let gamepad_availabilities = [
        GamepadAvailability::Initializing,
        GamepadAvailability::Available,
        GamepadAvailability::Unavailable,
    ];

    let actual = serde_json::json!({
        "targetWindow": target_window,
        "macosTargetWindow": macos_target_window,
        "recordingStatuses": recording_statuses,
        "recordingEvents": recording_events,
        "playbackStatuses": playback_statuses,
        "triggerFired": trigger_fired,
        "scheduleTriggerFired": schedule_trigger_fired,
        "scheduleStatuses": schedule_statuses,
        "emergencyStopStatus": emergency_stop_status,
        "platformSafetyStopStatus": platform_safety_stop_status,
        "emergencyStopHotkeyStatuses": emergency_stop_hotkey_statuses,
        "hotkeyRegistrationStatuses": hotkey_registration_statuses,
        "gamepadStatus": gamepad_status,
        "triggerHealthStatuses": trigger_health_statuses,
        "platformCapabilities": platform_capabilities,
        "triggers": triggers,
        "targets": targets,
        "playbackConfigs": playback_configs,
        "recordingEdits": recording_edits,
        "mouseButtons": mouse_buttons,
        "permissionCapabilityStates": permission_capability_states,
        "hotkeyCapabilityStates": hotkey_capability_states,
        "secureInputStates": secure_input_states,
        "userSessionStates": user_session_states,
        "runtimePlatforms": runtime_platforms,
        "inputCleanupStates": input_cleanup_states,
        "targetSelectionFailureKinds": target_selection_failure_kinds,
        "capabilityRequestKinds": capability_request_kinds,
        "gamepadAvailabilities": gamepad_availabilities,
    });
    let expected: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/ipc-v1-windows-status-contract.json"))
            .expect("parse shared Windows v1 IPC contract fixture");

    assert_eq!(actual, expected);
}
