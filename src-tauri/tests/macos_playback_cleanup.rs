#![cfg(all(target_os = "macos", feature = "native-test-harness"))]

use std::{collections::HashSet, env, path::Path, process::Command};

use serde::Deserialize;

const MATRIX_JSON: &str = include_str!("fixtures/macos-playback-cleanup-matrix.json");
const BUILD_GIT_COMMIT: &str = env!("AMC_BUILD_GIT_COMMIT");
const PLAYBACK_SOURCE: &str = include_str!("../src/macos_playback.rs");
const MACOS_PLATFORM_SOURCE: &str = include_str!("../src/macos_impl.rs");
const SHARED_PLAYBACK_SOURCE: &str = include_str!("../src/playback.rs");
const LIFECYCLE_SOURCE: &str = include_str!("../src/lifecycle.rs");
const SCHEMA_SOURCE: &str = include_str!("../src/schema_v2.rs");
const LIB_SOURCE: &str = include_str!("../src/lib.rs");
const BUILD_SOURCE: &str = include_str!("../build.rs");
const CARGO_MANIFEST: &str = include_str!("../Cargo.toml");
const CARGO_LOCK: &str = include_str!("../Cargo.lock");
const HARNESS_SOURCE: &str = include_str!("macos_playback_cleanup.rs");

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum EvidenceMode {
    BuildOnly,
    AutomatedContract,
    PendingLive,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Matrix {
    schema_version: u32,
    suite: String,
    hosted_ci_classification: EvidenceMode,
    production_playback_enabled: bool,
    serial: bool,
    opt_in_environment: String,
    live_evidence_issue: String,
    cases: Vec<MatrixCase>,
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
    posts_input: bool,
    expected_verdict: String,
}

fn matrix() -> Matrix {
    serde_json::from_str(MATRIX_JSON).expect("Phase 5 matrix must be valid JSON")
}

#[test]
fn matrix_keeps_hosted_ci_non_posting_and_moves_live_work_to_the_final_phase() {
    let matrix = matrix();
    assert_eq!(matrix.schema_version, 1);
    assert_eq!(matrix.suite, "macos-phase5-playback-cleanup");
    assert_eq!(matrix.hosted_ci_classification, EvidenceMode::BuildOnly);
    assert!(!matrix.production_playback_enabled);
    assert!(matrix.serial);
    assert_eq!(matrix.opt_in_environment, "AMC_NATIVE_INTEGRATION");
    assert_eq!(matrix.live_evidence_issue, "TIE-261");

    let sources = [
        PLAYBACK_SOURCE,
        MACOS_PLATFORM_SOURCE,
        LIB_SOURCE,
        HARNESS_SOURCE,
    ];
    let mut ids = HashSet::new();
    let mut requirements = HashSet::new();
    for case in matrix.cases {
        assert!(
            ids.insert(case.id.clone()),
            "duplicate case id: {}",
            case.id
        );
        assert!(
            requirements.insert(case.requirement.clone()),
            "duplicate requirement: {}",
            case.requirement
        );
        assert!(!case.expected_verdict.trim().is_empty());
        match case.evidence_mode {
            EvidenceMode::AutomatedContract | EvidenceMode::BuildOnly => {
                assert!(!case.operator_interaction);
                assert!(!case.posts_input);
                assert!(case.harness_command.is_none());
                let contract = case
                    .automated_contract
                    .expect("autonomous rows must name a compiled contract");
                assert!(
                    sources
                        .iter()
                        .any(|source| source.contains(&format!("fn {contract}("))),
                    "missing autonomous contract for {}: {contract}",
                    case.id
                );
            }
            EvidenceMode::PendingLive => {
                assert!(case.operator_interaction);
                assert!(case.posts_input);
                assert_eq!(
                    case.harness_command.as_deref(),
                    Some("post-observe-release")
                );
                assert!(case.automated_contract.is_none());
            }
        }
    }
}

#[test]
fn signed_observer_harness_is_provenance_bound_and_production_remains_disabled() {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src-tauri must have a repository parent");
    let head = git_output(repository, &["rev-parse", "HEAD"]);
    assert_eq!(BUILD_GIT_COMMIT, head);
    for (path, contents) in [
        ("src-tauri/src/macos_playback.rs", PLAYBACK_SOURCE),
        ("src-tauri/src/macos_impl.rs", MACOS_PLATFORM_SOURCE),
        ("src-tauri/src/playback.rs", SHARED_PLAYBACK_SOURCE),
        ("src-tauri/src/lifecycle.rs", LIFECYCLE_SOURCE),
        ("src-tauri/src/schema_v2.rs", SCHEMA_SOURCE),
        ("src-tauri/src/lib.rs", LIB_SOURCE),
        ("src-tauri/build.rs", BUILD_SOURCE),
        ("src-tauri/Cargo.toml", CARGO_MANIFEST),
        ("src-tauri/Cargo.lock", CARGO_LOCK),
        ("src-tauri/tests/macos_playback_cleanup.rs", HARNESS_SOURCE),
    ] {
        assert_eq!(
            git_blob(repository, &head, path),
            contents.as_bytes(),
            "compiled source differs from {head}:{path}"
        );
    }
    assert_eq!(
        git_blob(
            repository,
            &head,
            "src-tauri/tests/fixtures/macos-playback-cleanup-matrix.json"
        ),
        MATRIX_JSON.as_bytes()
    );
    assert!(MACOS_PLATFORM_SOURCE.contains("dispatch is disabled"));
    assert!(PLAYBACK_SOURCE.contains("CGEventSourceStateID::Private"));
    assert!(PLAYBACK_SOURCE.contains("CGEventTapLocation::HIDEventTap"));
    assert!(PLAYBACK_SOURCE.contains("struct NativePlaybackAdapter"));
    assert!(LIB_SOURCE.contains("pub struct MacosPlaybackHarness"));
    assert!(LIB_SOURCE.contains("pub fn stop(&self)"));
    assert!(PLAYBACK_SOURCE.contains("dispatch_validated_pointer_move"));
    assert!(PLAYBACK_SOURCE.contains("dispatch_validated_pointer_action"));
    assert!(PLAYBACK_SOURCE.contains("dispatch_validated_nonpointer_action"));
    assert!(PLAYBACK_SOURCE.contains("CGEventSourceStateID::CombinedSessionState"));
    assert!(MACOS_PLATFORM_SOURCE.contains("dispatch_unconditional_playback_cleanup"));
    assert!(!PLAYBACK_SOURCE.contains("CGEventPostToPid"));
    assert!(CARGO_MANIFEST.contains("native-test-harness = []"));
}

#[test]
#[ignore = "requires signed live posting and observation; execute only under Final Phase TIE-261"]
fn signed_live_post_observer_is_deferred() {
    assert_eq!(
        env::var("AMC_NATIVE_INTEGRATION").ok().as_deref(),
        Some("1"),
        "set AMC_NATIVE_INTEGRATION=1 only for the isolated signed harness"
    );
    assert!(
        env::var_os("CI").is_none(),
        "hosted CI must never post input"
    );
    assert_eq!(
        env::var("AMC_MACOS_PHASE5_CASE").ok().as_deref(),
        Some("post-observe-release")
    );
    let repository = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src-tauri must have a repository parent");
    assert_eq!(
        git_output(repository, &["rev-parse", "HEAD"]),
        BUILD_GIT_COMMIT
    );
    assert_eq!(
        git_output(repository, &["status", "--porcelain"]),
        "",
        "live evidence requires a clean immutable source tree"
    );
    panic!("live Phase 5 posting remains intentionally deferred to TIE-261");
}

fn git_output(repository: &Path, args: &[&str]) -> String {
    let output = Command::new("/usr/bin/git")
        .arg("-C")
        .arg(repository)
        .args(args)
        .output()
        .expect("run Git for provenance verification");
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

fn git_blob(repository: &Path, commit: &str, path: &str) -> Vec<u8> {
    let output = Command::new("/usr/bin/git")
        .arg("-C")
        .arg(repository)
        .args(["show", &format!("{commit}:{path}")])
        .output()
        .expect("read committed source");
    assert!(output.status.success());
    output.stdout
}
