#![cfg(all(target_os = "macos", feature = "native-test-harness"))]

use std::{
    collections::HashSet,
    env, fs,
    path::Path,
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};

use auto_macro_clicker_lib::native_test::{current_macos_display_topology, MacosRecordingHarness};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const MATRIX_JSON: &str = include_str!("fixtures/macos-emergency-recording-matrix.json");
const BUILD_GIT_COMMIT: &str = env!("AMC_BUILD_GIT_COMMIT");
const RECORDING_SOURCE: &str = include_str!("../src/macos_recording.rs");
const TRIGGER_SOURCE: &str = include_str!("../src/triggers.rs");
const PLATFORM_SOURCE: &str = include_str!("../src/macos_impl.rs");
const HARNESS_SOURCE: &str = include_str!("macos_emergency_recording.rs");

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Matrix {
    schema_version: u32,
    suite: String,
    hosted_ci_classification: EvidenceMode,
    production_recording_enabled: bool,
    serial: bool,
    opt_in_environment: String,
    live_evidence_issue: String,
    cases: Vec<MatrixCase>,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum EvidenceMode {
    BuildOnly,
    AutomatedContract,
    PendingLive,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MatrixCase {
    id: String,
    requirement: String,
    evidence_mode: EvidenceMode,
    automated_contract: Option<String>,
    harness_command: Option<String>,
    operator_interaction: bool,
    expected_verdict: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SanitizedReceipt<'a> {
    schema_version: u32,
    suite: &'a str,
    source_commit: &'a str,
    matrix_sha256: String,
    case_id: &'a str,
    evidence_mode: EvidenceMode,
    production_recording_enabled: bool,
    captured_step_count: usize,
    interrupted_by_emergency: bool,
}

fn matrix() -> Matrix {
    serde_json::from_str(MATRIX_JSON).expect("Phase 4 matrix must be valid JSON")
}

#[test]
fn matrix_moves_every_interactive_row_to_the_final_phase() {
    let matrix = matrix();
    assert_eq!(matrix.schema_version, 1);
    assert_eq!(matrix.suite, "macos-phase4-emergency-recording");
    assert_eq!(matrix.hosted_ci_classification, EvidenceMode::BuildOnly);
    assert!(!matrix.production_recording_enabled);
    assert!(matrix.serial);
    assert_eq!(matrix.opt_in_environment, "AMC_NATIVE_INTEGRATION");
    assert_eq!(matrix.live_evidence_issue, "TIE-264");

    let mut ids = HashSet::new();
    let mut requirements = HashSet::new();
    for case in &matrix.cases {
        assert!(ids.insert(&case.id), "duplicate case id: {}", case.id);
        assert!(
            requirements.insert(&case.requirement),
            "duplicate requirement: {}",
            case.requirement
        );
        assert!(!case.expected_verdict.trim().is_empty());
        match case.evidence_mode {
            EvidenceMode::AutomatedContract | EvidenceMode::BuildOnly => {
                assert!(!case.operator_interaction);
                let contract = case
                    .automated_contract
                    .as_deref()
                    .expect("autonomous rows must name their compiled contract");
                assert!(
                    [
                        RECORDING_SOURCE,
                        TRIGGER_SOURCE,
                        PLATFORM_SOURCE,
                        HARNESS_SOURCE,
                    ]
                    .iter()
                    .any(|source| source.contains(&format!("fn {contract}("))),
                    "missing autonomous contract for {}: {contract}",
                    case.id
                );
                assert!(case.harness_command.is_none());
            }
            EvidenceMode::PendingLive => {
                assert!(case.operator_interaction);
                assert_eq!(case.harness_command.as_deref(), Some("capture-observe"));
            }
        }
    }
}

#[test]
fn signed_harness_is_provenance_bound_and_production_remains_disabled() {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src-tauri must have a repository parent");
    let head = git_output(repository, &["rev-parse", "HEAD"]);
    assert_eq!(BUILD_GIT_COMMIT, head);
    assert_eq!(
        git_blob(
            repository,
            &head,
            "src-tauri/tests/fixtures/macos-emergency-recording-matrix.json",
        ),
        MATRIX_JSON.as_bytes()
    );
    assert!(PLATFORM_SOURCE
        .contains("pub type NativeRecorder = UnavailableRecorder<SchemaV2InputStep>"));
    assert!(RECORDING_SOURCE.contains("CGEventTapOptions::ListenOnly"));
    assert!(RECORDING_SOURCE.contains("CGEventTapLocation::SessionEventTap"));
}

#[test]
#[ignore = "requires a signed opt-in GUI runner; execute only under Final Phase TIE-264"]
fn signed_event_tap_capture_observer() {
    assert_eq!(
        env::var("AMC_NATIVE_INTEGRATION").ok().as_deref(),
        Some("1"),
        "set AMC_NATIVE_INTEGRATION=1 only for the isolated signed harness"
    );
    assert!(env::var_os("CI").is_none(), "hosted CI is build-only");
    assert_eq!(
        env::var("AMC_MACOS_PHASE4_CASE").ok().as_deref(),
        Some("capture-observe"),
        "select only the capture-observe Phase 4 case"
    );

    let repository = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src-tauri must have a repository parent");
    let head = git_output(repository, &["rev-parse", "HEAD"]);
    assert_eq!(head, BUILD_GIT_COMMIT);
    assert_eq!(git_output(repository, &["status", "--porcelain"]), "");

    let topology = current_macos_display_topology().expect("capture a coherent display topology");
    let app_frontmost = Arc::new(AtomicBool::new(false));
    let harness = MacosRecordingHarness::new(topology, HashSet::new(), app_frontmost.clone());
    let session = harness
        .start(
            "phase4-sanitized-observer".into(),
            None,
            true,
            true,
            true,
            true,
        )
        .expect("start the listen-only session event tap");

    thread::sleep(Duration::from_secs(2));
    let steps = harness
        .finish("phase4-sanitized-observer", &session)
        .expect("finish a gap-free capture");
    harness
        .complete_finalization()
        .expect("release retained draft ownership");
    app_frontmost.store(false, Ordering::SeqCst);

    let receipt = SanitizedReceipt {
        schema_version: 1,
        suite: "macos-phase4-emergency-recording",
        source_commit: BUILD_GIT_COMMIT,
        matrix_sha256: format!("{:x}", Sha256::digest(MATRIX_JSON.as_bytes())),
        case_id: "capture-observe",
        evidence_mode: EvidenceMode::PendingLive,
        production_recording_enabled: false,
        captured_step_count: steps.len(),
        interrupted_by_emergency: false,
    };
    let path = env::var("AMC_MACOS_PHASE4_RECEIPT")
        .expect("AMC_MACOS_PHASE4_RECEIPT must name the sanitized output file");
    fs::write(
        path,
        serde_json::to_vec_pretty(&receipt).expect("serialize sanitized receipt"),
    )
    .expect("write sanitized Phase 4 receipt");
}

fn git_output(repository: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(repository)
        .output()
        .expect("run git for provenance verification");
    assert!(
        output.status.success(),
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .expect("git output must be UTF-8")
        .trim()
        .to_string()
}

fn git_blob(repository: &Path, commit: &str, path: &str) -> Vec<u8> {
    let output = Command::new("git")
        .args(["show", &format!("{commit}:{path}")])
        .current_dir(repository)
        .output()
        .expect("read committed matrix");
    assert!(
        output.status.success(),
        "matrix must exist in source commit"
    );
    output.stdout
}
