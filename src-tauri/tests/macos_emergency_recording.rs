#![cfg(all(target_os = "macos", feature = "native-test-harness"))]

use std::{
    collections::{BTreeMap, HashSet},
    env, fs,
    path::{Path, PathBuf},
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
const MACOS_PLATFORM_SOURCE: &str = include_str!("../src/macos_impl.rs");
const PLATFORM_SOURCE: &str = include_str!("../src/platform.rs");
const LIB_SOURCE: &str = include_str!("../src/lib.rs");
const LIFECYCLE_SOURCE: &str = include_str!("../src/lifecycle.rs");
const MODEL_SOURCE: &str = include_str!("../src/model.rs");
const SCHEMA_SOURCE: &str = include_str!("../src/schema_v2.rs");
const SHORTCUT_SOURCE: &str = include_str!("../src/shortcut.rs");
const BUILD_SOURCE: &str = include_str!("../build.rs");
const CARGO_MANIFEST: &str = include_str!("../Cargo.toml");
const CARGO_LOCK: &str = include_str!("../Cargo.lock");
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
    source_sha256: BTreeMap<&'static str, String>,
    signing_identifier: String,
    team_identifier: String,
    designated_requirement_sha256: String,
    runner_executable_sha256: String,
    case_id: &'a str,
    evidence_mode: EvidenceMode,
    production_recording_enabled: bool,
    captured_step_count: usize,
    interrupted_by_emergency: bool,
}

struct SourceArtifact {
    path: &'static str,
    contents: &'static str,
}

struct SigningMetadata {
    identifier: String,
    team_identifier: String,
    designated_requirement: String,
}

fn safety_sources() -> [SourceArtifact; 13] {
    [
        SourceArtifact {
            path: "src-tauri/src/macos_recording.rs",
            contents: RECORDING_SOURCE,
        },
        SourceArtifact {
            path: "src-tauri/src/triggers.rs",
            contents: TRIGGER_SOURCE,
        },
        SourceArtifact {
            path: "src-tauri/src/macos_impl.rs",
            contents: MACOS_PLATFORM_SOURCE,
        },
        SourceArtifact {
            path: "src-tauri/src/platform.rs",
            contents: PLATFORM_SOURCE,
        },
        SourceArtifact {
            path: "src-tauri/src/lib.rs",
            contents: LIB_SOURCE,
        },
        SourceArtifact {
            path: "src-tauri/src/lifecycle.rs",
            contents: LIFECYCLE_SOURCE,
        },
        SourceArtifact {
            path: "src-tauri/src/model.rs",
            contents: MODEL_SOURCE,
        },
        SourceArtifact {
            path: "src-tauri/src/schema_v2.rs",
            contents: SCHEMA_SOURCE,
        },
        SourceArtifact {
            path: "src-tauri/src/shortcut.rs",
            contents: SHORTCUT_SOURCE,
        },
        SourceArtifact {
            path: "src-tauri/build.rs",
            contents: BUILD_SOURCE,
        },
        SourceArtifact {
            path: "src-tauri/Cargo.toml",
            contents: CARGO_MANIFEST,
        },
        SourceArtifact {
            path: "src-tauri/Cargo.lock",
            contents: CARGO_LOCK,
        },
        SourceArtifact {
            path: "src-tauri/tests/macos_emergency_recording.rs",
            contents: HARNESS_SOURCE,
        },
    ]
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
                    safety_sources()
                        .iter()
                        .any(|source| source.contents.contains(&format!("fn {contract}("))),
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
    assert_source_provenance(repository, &head);
    assert!(MACOS_PLATFORM_SOURCE
        .contains("pub type NativeRecorder = UnavailableRecorder<SchemaV2InputStep>"));
    assert!(RECORDING_SOURCE.contains("CGEventTapOptions::ListenOnly"));
    // Still inside the session, never at the HID level.
    assert!(RECORDING_SOURCE.contains("CGEventTapLocation::AnnotatedSessionEventTap"));
    assert!(!RECORDING_SOURCE.contains("CGEventTapLocation::HIDEventTap"));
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
    assert_source_provenance(repository, &head);
    let executable = env::current_exe().expect("resolve the signed Phase 4 harness executable");
    let signing = verify_signing_identity(&executable);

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
        source_sha256: safety_source_hashes(),
        signing_identifier: signing.identifier,
        team_identifier: signing.team_identifier,
        designated_requirement_sha256: format!(
            "{:x}",
            Sha256::digest(signing.designated_requirement.as_bytes())
        ),
        runner_executable_sha256: format!(
            "{:x}",
            Sha256::digest(
                fs::read(executable).expect("hash the signed Phase 4 harness executable")
            )
        ),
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

fn assert_source_provenance(repository: &Path, commit: &str) {
    for source in safety_sources() {
        assert_eq!(
            git_blob(repository, commit, source.path),
            source.contents.as_bytes(),
            "compiled source differs from {commit}:{}",
            source.path
        );
    }
    assert_eq!(
        git_blob(
            repository,
            commit,
            "src-tauri/tests/fixtures/macos-emergency-recording-matrix.json",
        ),
        MATRIX_JSON.as_bytes(),
        "compiled matrix differs from {commit}"
    );
}

fn safety_source_hashes() -> BTreeMap<&'static str, String> {
    safety_sources()
        .into_iter()
        .map(|source| {
            (
                source.path,
                format!("{:x}", Sha256::digest(source.contents.as_bytes())),
            )
        })
        .collect()
}

fn verify_signing_identity(executable: &PathBuf) -> SigningMetadata {
    let verify = Command::new("codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(executable)
        .output()
        .expect("run codesign verification");
    assert!(
        verify.status.success(),
        "Phase 4 harness signature verification failed: {}",
        String::from_utf8_lossy(&verify.stderr)
    );

    let display = codesign_output(executable, &["-d", "--verbose=4"]);
    let requirement = codesign_output(executable, &["-d", "-r-"]);
    let identifier = codesign_field(&display, "Identifier=");
    let team_identifier = codesign_field(&display, "TeamIdentifier=");
    assert_ne!(
        team_identifier, "not set",
        "an ad-hoc signature is insufficient"
    );
    let designated_requirement = requirement
        .lines()
        .find_map(|line| line.trim().strip_prefix("designated => "))
        .expect("codesign must expose a designated requirement")
        .to_string();

    assert_eq!(
        env::var("AMC_MACOS_SIGNING_IDENTIFIER")
            .expect("AMC_MACOS_SIGNING_IDENTIFIER must pin the harness signing identifier"),
        identifier
    );
    assert_eq!(
        env::var("AMC_MACOS_TEAM_IDENTIFIER")
            .expect("AMC_MACOS_TEAM_IDENTIFIER must pin the harness team identifier"),
        team_identifier
    );
    assert_eq!(
        env::var("AMC_MACOS_DESIGNATED_REQUIREMENT_SHA256").expect(
            "AMC_MACOS_DESIGNATED_REQUIREMENT_SHA256 must pin the harness requirement hash"
        ),
        format!("{:x}", Sha256::digest(designated_requirement.as_bytes()))
    );

    SigningMetadata {
        identifier,
        team_identifier,
        designated_requirement,
    }
}

fn codesign_output(executable: &Path, args: &[&str]) -> String {
    let output = Command::new("codesign")
        .args(args)
        .arg(executable)
        .output()
        .expect("inspect Phase 4 harness signature");
    assert!(
        output.status.success(),
        "codesign {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn codesign_field(output: &str, prefix: &str) -> String {
    output
        .lines()
        .find_map(|line| line.trim().strip_prefix(prefix))
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| panic!("codesign output must include {prefix}"))
        .to_string()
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
