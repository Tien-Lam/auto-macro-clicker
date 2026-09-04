#![cfg(all(target_os = "macos", feature = "native-test-harness"))]

use std::{
    collections::HashSet,
    env, fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
    sync::{Mutex, MutexGuard},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

static NATIVE_TEST_LOCK: Mutex<()> = Mutex::new(());
const MATRIX_JSON: &str = include_str!("fixtures/macos-target-safety-matrix.json");
const BUILD_GIT_COMMIT: &str = env!("AMC_BUILD_GIT_COMMIT");
const MACOS_IMPLEMENTATION_SOURCE: &str = include_str!("../src/macos_impl.rs");
const PLATFORM_SOURCE: &str = include_str!("../src/platform.rs");
const ALLOWED_HARNESS_COMMANDS: &[&str] = &[
    "ambiguity-refusal",
    "display-monitor",
    "lifecycle-probe",
    "permission-monitor",
    "pointer-overlay-refusal",
    "preflight",
    "process-relaunch-refusal",
    "protected-refusal",
    "same-pid-exec-refusal",
    "same-process-focus-refusal",
    "stale-identity",
    "window-recreation-refusal",
];
const POSTING_HARNESS_COMMANDS: &[&str] = &[
    "pointer-overlay-refusal",
    "process-relaunch-refusal",
    "same-pid-exec-refusal",
    "same-process-focus-refusal",
    "window-recreation-refusal",
];
const REQUIRED_CASES: &[&str] = &[
    "staleWindowId",
    "recycledWindowId",
    "recycledPid",
    "processRelaunch",
    "staleProcessIdentity",
    "samePidExec",
    "windowRecreation",
    "appRestart",
    "wrongSameAppWindow",
    "identicalCandidates",
    "titleChange",
    "overlay",
    "modalSheet",
    "focusRefusal",
    "spaceChange",
    "pointerDisplacement",
    "protectedSystemSurface",
    "permissionRevoked",
    "tccStates",
    "secureInputTransition",
    "sessionTransition",
    "displayTopologyChange",
    "displayLayouts",
    "productionNativeDisabled",
    "hardwareOsGate",
];

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Matrix {
    schema_version: u32,
    suite: String,
    hosted_ci_classification: EvidenceMode,
    production_dispatch_enabled: bool,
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
    SignedGui,
    OperatorLive,
    PendingLive,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MatrixCase {
    id: String,
    requirement: String,
    evidence_mode: EvidenceMode,
    harness_command: Option<String>,
    automated_contract: Option<String>,
    #[serde(default)]
    required_variants: Vec<String>,
    posts_input: bool,
    operator_interaction: bool,
    expected_verdict: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LiveReceipt<'a> {
    schema_version: u32,
    suite: &'a str,
    created_at_unix_ms: u64,
    source_commit: String,
    source_tree_clean: bool,
    matrix_sha256: String,
    runner_executable_sha256: String,
    case_id: &'a str,
    requirement: &'a str,
    evidence_mode: EvidenceMode,
    hosted_ci: bool,
    production_dispatch_enabled: bool,
    harness_command: &'a str,
    expected_verdict: &'a str,
    variant: Option<&'a str>,
    machine_readable_helper_evidence: bool,
    harness_command_passed: bool,
    artifacts: Vec<ArtifactDigest>,
    host: ReceiptHost,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ReceiptHost {
    product_name: String,
    product_version: String,
    build_version: String,
    process_architecture: String,
    apple_silicon_capable: bool,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct ArtifactDigest {
    relative_path: String,
    sha256: String,
}

fn matrix() -> Matrix {
    serde_json::from_str(MATRIX_JSON).expect("macOS target-safety matrix must be valid JSON")
}

fn native_test_lock() -> MutexGuard<'static, ()> {
    NATIVE_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[test]
fn matrix_contract_is_complete_and_hosted_ci_is_build_only() {
    let matrix = matrix();
    assert_eq!(matrix.schema_version, 1);
    assert_eq!(matrix.suite, "macos-phase3-target-safety");
    assert_eq!(matrix.hosted_ci_classification, EvidenceMode::BuildOnly);
    assert!(!matrix.production_dispatch_enabled);
    assert!(matrix.serial);
    assert_eq!(matrix.opt_in_environment, "AMC_NATIVE_INTEGRATION");
    assert_eq!(matrix.live_evidence_issue, "TIE-263");

    let mut ids = HashSet::new();
    let mut requirements = HashSet::new();
    for case in &matrix.cases {
        assert!(
            ids.insert(case.id.as_str()),
            "duplicate case id: {}",
            case.id
        );
        assert!(
            requirements.insert(case.requirement.as_str()),
            "duplicate requirement: {}",
            case.requirement
        );
        assert!(!case.expected_verdict.trim().is_empty());
        if matches!(
            case.evidence_mode,
            EvidenceMode::SignedGui | EvidenceMode::OperatorLive
        ) {
            assert!(case.harness_command.is_some());
        }
        if case.evidence_mode == EvidenceMode::AutomatedContract {
            let contract = case
                .automated_contract
                .as_deref()
                .expect("automated evidence must name its executable contract test");
            assert!(
                [MACOS_IMPLEMENTATION_SOURCE, PLATFORM_SOURCE]
                    .iter()
                    .any(|source| source.contains(&format!("fn {contract}("))),
                "automated contract test is missing for {}: {contract}",
                case.id
            );
            assert!(case.harness_command.is_none());
        }
        if let Some(command) = case.harness_command.as_deref() {
            assert!(
                ALLOWED_HARNESS_COMMANDS.contains(&command),
                "unapproved harness command for {}: {command}",
                case.id
            );
            assert_eq!(
                case.posts_input,
                POSTING_HARNESS_COMMANDS.contains(&command),
                "posting classification does not match the isolated harness command for {}",
                case.id
            );
        }
        if case.posts_input {
            assert_eq!(case.evidence_mode, EvidenceMode::SignedGui);
            assert!(!case.operator_interaction);
        }
        if case.evidence_mode == EvidenceMode::PendingLive {
            assert!(case.operator_interaction);
            assert!(case.harness_command.is_none());
        }
        if !case.required_variants.is_empty() && case.evidence_mode != EvidenceMode::PendingLive {
            assert_eq!(
                case.requirement, "sessionTransition",
                "runnable variants must be wired to a scenario-specific helper: {}",
                case.id
            );
        }
        let mut variants = HashSet::new();
        for variant in &case.required_variants {
            assert!(!variant.trim().is_empty());
            assert!(
                variants.insert(variant.as_str()),
                "duplicate variant for {}: {variant}",
                case.id
            );
        }
    }
    for required in REQUIRED_CASES {
        assert!(
            requirements.contains(required),
            "missing matrix case: {required}"
        );
    }
    assert_required_variants(
        &matrix,
        "tccStates",
        &["fresh", "denied", "granted", "revoked"],
    );
    assert_required_variants(
        &matrix,
        "hardwareOsGate",
        &["minimum-supported-apple-silicon", "current-apple-silicon"],
    );
}

#[test]
fn compiled_runner_matches_the_checked_out_commit_and_matrix() {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src-tauri must have a repository parent");
    let head = git_output(repository, &["rev-parse", "HEAD"]);
    assert_eq!(BUILD_GIT_COMMIT, head);
    assert_eq!(
        git_blob(
            repository,
            &head,
            "src-tauri/tests/fixtures/macos-target-safety-matrix.json",
        ),
        MATRIX_JSON.as_bytes()
    );
}

#[test]
fn receipt_artifacts_use_relative_paths_and_content_digests() {
    let root = env::temp_dir().join(format!(
        "auto-macro-clicker-matrix-artifacts-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock must be after Unix epoch")
            .as_nanos()
    ));
    let nested = root.join("native");
    fs::create_dir_all(&nested).expect("create temporary evidence directory");
    fs::write(nested.join("observation.jsonl"), b"abc").expect("write temporary evidence artifact");

    let artifacts = evidence_artifacts(&root);
    assert_eq!(artifacts.len(), 1);
    assert_eq!(artifacts[0].relative_path, "native/observation.jsonl");
    assert_eq!(
        artifacts[0].sha256,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert!(receipt_artifacts_match(&root, &artifacts));
    fs::write(nested.join("observation.jsonl"), b"changed")
        .expect("tamper with temporary evidence artifact");
    assert!(!receipt_artifacts_match(&root, &artifacts));

    fs::remove_dir_all(&root).expect("remove temporary evidence directory");
}

#[test]
fn receipt_schema_includes_reproducible_source_and_host_provenance() {
    let source_commit = "0123456789abcdef0123456789abcdef01234567".to_string();
    let receipt = LiveReceipt {
        schema_version: 2,
        suite: "macos-phase3-target-safety",
        created_at_unix_ms: 1_788_486_956_990,
        source_commit: source_commit.clone(),
        source_tree_clean: true,
        matrix_sha256: "a".repeat(64),
        runner_executable_sha256: "b".repeat(64),
        case_id: "stale-process-identity",
        requirement: "staleProcessIdentity",
        evidence_mode: EvidenceMode::SignedGui,
        hosted_ci: false,
        production_dispatch_enabled: false,
        harness_command: "stale-identity",
        expected_verdict: "refused",
        variant: None,
        machine_readable_helper_evidence: true,
        harness_command_passed: true,
        artifacts: vec![ArtifactDigest {
            relative_path: "native/harness.jsonl".into(),
            sha256: "c".repeat(64),
        }],
        host: ReceiptHost {
            product_name: "macOS".into(),
            product_version: "26.6.2".into(),
            build_version: "25G83".into(),
            process_architecture: "arm64".into(),
            apple_silicon_capable: true,
        },
    };

    let json = serde_json::to_value(receipt).expect("serialize provenance receipt contract");
    assert_eq!(json["schemaVersion"], 2);
    assert_eq!(json["sourceCommit"], source_commit);
    assert_eq!(json["sourceTreeClean"], true);
    assert_eq!(json["matrixSha256"].as_str().unwrap().len(), 64);
    assert_eq!(json["runnerExecutableSha256"].as_str().unwrap().len(), 64);
    assert_eq!(json["host"]["productVersion"], "26.6.2");
    assert_eq!(json["host"]["buildVersion"], "25G83");
    assert_eq!(json["host"]["processArchitecture"], "arm64");
    assert_eq!(json["host"]["appleSiliconCapable"], true);
}

#[test]
#[ignore = "requires an explicitly selected signed macOS GUI case and AMC_NATIVE_INTEGRATION=1"]
fn signed_gui_target_safety_case() {
    let _guard = native_test_lock();
    assert_eq!(
        env::var("AMC_NATIVE_INTEGRATION").ok().as_deref(),
        Some("1"),
        "set AMC_NATIVE_INTEGRATION=1 only in the disposable live-test session"
    );
    assert!(
        env::var_os("CI").is_none(),
        "hosted CI is build-only and must not execute signed GUI cases"
    );

    let selected = env::var("AMC_MACOS_ACCEPTANCE_CASE")
        .expect("AMC_MACOS_ACCEPTANCE_CASE must name exactly one matrix case");
    let matrix = matrix();
    let case = matrix
        .cases
        .iter()
        .find(|case| case.id == selected)
        .unwrap_or_else(|| panic!("unknown macOS target-safety case: {selected}"));
    assert!(
        matches!(
            case.evidence_mode,
            EvidenceMode::SignedGui | EvidenceMode::OperatorLive
        ),
        "{} is covered by {:?}, not the signed GUI runner",
        case.id,
        case.evidence_mode
    );
    let harness_command = case
        .harness_command
        .as_deref()
        .expect("live case must declare a harness command");
    let selected_variant = env::var("AMC_MACOS_ACCEPTANCE_VARIANT").ok();
    if !case.required_variants.is_empty() {
        let variant = selected_variant
            .as_deref()
            .expect("AMC_MACOS_ACCEPTANCE_VARIANT must select one required case variant");
        assert!(
            case.required_variants
                .iter()
                .any(|allowed| allowed == variant),
            "unknown variant for {}: {variant}",
            case.id
        );
    } else {
        assert!(
            selected_variant.is_none(),
            "{} has no variants; remove AMC_MACOS_ACCEPTANCE_VARIANT",
            case.id
        );
    }
    if case.posts_input {
        assert_eq!(
            env::var("AMC_MACOS_PHASE0_POST").ok().as_deref(),
            Some("1"),
            "this isolated refusal probe requires the additional AMC_MACOS_PHASE0_POST=1 opt-in"
        );
    }

    let repository = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src-tauri must have a repository parent");
    let source_commit = git_output(repository, &["rev-parse", "HEAD"]);
    assert_eq!(
        source_commit.len(),
        40,
        "live evidence requires a full Git commit identity"
    );
    assert!(
        source_commit.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "live evidence requires a hexadecimal Git commit identity"
    );
    assert_eq!(
        BUILD_GIT_COMMIT, source_commit,
        "the compiled live runner does not match the checked-out Git commit"
    );
    let committed_matrix = git_blob(
        repository,
        &source_commit,
        "src-tauri/tests/fixtures/macos-target-safety-matrix.json",
    );
    assert_eq!(
        committed_matrix,
        MATRIX_JSON.as_bytes(),
        "the embedded matrix does not match the recorded Git commit"
    );
    let source_tree_clean = git_output(repository, &["status", "--porcelain"]).is_empty();
    assert!(
        source_tree_clean,
        "live evidence requires a clean source tree so the tested code is reproducible"
    );
    let host = receipt_host();
    let runner_executable = env::current_exe().expect("resolve live runner executable");
    let runner_executable_sha256 = sha256_file(&runner_executable);
    let evidence_dir = evidence_directory(repository, &case.id);
    fs::create_dir_all(
        evidence_dir
            .parent()
            .expect("acceptance evidence directory must have a parent"),
    )
    .expect("create acceptance evidence parent");
    fs::create_dir(&evidence_dir)
        .expect("acceptance evidence directory must be new and must not be reused");
    let native_dir = evidence_dir.join("native");
    let evidence_file = evidence_dir.join("harness.jsonl");

    let mut command = Command::new(repository.join("scripts/macos-phase0.sh"));
    command
        .arg(harness_command)
        .env("AMC_MACOS_PHASE0", "1")
        .env("AMC_MACOS_PHASE0_EVIDENCE", &evidence_file)
        .env("AMC_MACOS_PHASE0_INVENTORY_DIR", &native_dir)
        .env("AMC_MACOS_PHASE0_PERMISSION_MONITOR_DIR", &native_dir)
        .env("AMC_MACOS_PHASE0_DISPLAY_MONITOR_DIR", &native_dir);
    if case.posts_input {
        command.env("AMC_MACOS_PHASE0_POST", "1");
    } else {
        command.env_remove("AMC_MACOS_PHASE0_POST");
    }
    if case.requirement == "sessionTransition" {
        command.env(
            "AMC_MACOS_PHASE0_LIFECYCLE_EVENT",
            selected_variant
                .as_deref()
                .expect("session transition must select one lifecycle event"),
        );
    }
    let status = command
        .status()
        .expect("launch isolated signed macOS harness");
    let machine_readable_helper_evidence =
        helper_evidence_present(harness_command, &native_dir, &evidence_file);
    let artifacts = evidence_artifacts(&evidence_dir);
    assert_eq!(
        git_output(repository, &["rev-parse", "HEAD"]),
        source_commit,
        "source commit changed while the live case was running"
    );
    assert!(
        git_output(repository, &["status", "--porcelain"]).is_empty(),
        "source tree changed while the live case was running"
    );

    let receipt = LiveReceipt {
        schema_version: 2,
        suite: &matrix.suite,
        created_at_unix_ms: unix_time_millis(),
        source_commit,
        source_tree_clean,
        matrix_sha256: sha256_bytes(MATRIX_JSON.as_bytes()),
        runner_executable_sha256,
        case_id: &case.id,
        requirement: &case.requirement,
        evidence_mode: case.evidence_mode,
        hosted_ci: false,
        production_dispatch_enabled: false,
        harness_command,
        expected_verdict: &case.expected_verdict,
        variant: selected_variant.as_deref(),
        machine_readable_helper_evidence,
        harness_command_passed: status.success() && machine_readable_helper_evidence,
        artifacts,
        host,
    };
    let receipt_bytes = serde_json::to_vec_pretty(&receipt).expect("serialize matrix receipt");
    fs::write(evidence_dir.join("matrix-receipt.json"), &receipt_bytes)
        .expect("write matrix receipt");
    let receipt_sha256 = sha256_bytes(&receipt_bytes);
    fs::write(
        evidence_dir.join("matrix-receipt.sha256"),
        format!("{receipt_sha256}  matrix-receipt.json\n"),
    )
    .expect("write matrix receipt digest");
    assert!(
        receipt_artifacts_match(&evidence_dir, &receipt.artifacts),
        "matrix receipt does not match its evidence artifacts"
    );
    assert!(status.success(), "signed GUI case failed: {}", case.id);
    assert!(
        machine_readable_helper_evidence,
        "signed GUI case produced no machine-readable helper evidence: {}",
        case.id
    );
}

fn evidence_artifacts(evidence_dir: &Path) -> Vec<ArtifactDigest> {
    let mut files = Vec::new();
    collect_evidence_files(evidence_dir, evidence_dir, &mut files);
    files.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    files
}

fn receipt_artifacts_match(evidence_dir: &Path, expected: &[ArtifactDigest]) -> bool {
    evidence_artifacts(evidence_dir) == expected
}

fn collect_evidence_files(root: &Path, directory: &Path, artifacts: &mut Vec<ArtifactDigest>) {
    let entries = fs::read_dir(directory).expect("read acceptance evidence directory");
    for entry in entries {
        let entry = entry.expect("read acceptance evidence entry");
        let file_type = entry.file_type().expect("read evidence file type");
        let path = entry.path();
        if file_type.is_dir() {
            collect_evidence_files(root, &path, artifacts);
        } else if file_type.is_file() {
            let relative_path = path
                .strip_prefix(root)
                .expect("evidence artifact must remain inside its run directory")
                .to_string_lossy()
                .replace('\\', "/");
            if matches!(
                relative_path.as_str(),
                "matrix-receipt.json" | "matrix-receipt.sha256"
            ) {
                continue;
            }
            artifacts.push(ArtifactDigest {
                relative_path,
                sha256: sha256_file(&path),
            });
        }
    }
}

fn sha256_file(path: &Path) -> String {
    let mut file = fs::File::open(path).expect("open acceptance evidence artifact");
    let mut digest = Sha256::new();
    let mut buffer = [0_u8; 16 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .expect("read acceptance evidence artifact");
        if read == 0 {
            break;
        }
        digest.update(&buffer[..read]);
    }
    format!("{:x}", digest.finalize())
}

fn sha256_bytes(bytes: &[u8]) -> String {
    let mut digest = Sha256::new();
    digest.update(bytes);
    format!("{:x}", digest.finalize())
}

fn git_output(repository: &Path, args: &[&str]) -> String {
    let output = Command::new("/usr/bin/git")
        .arg("-C")
        .arg(repository)
        .args(args)
        .output()
        .expect("run Git for live evidence provenance");
    assert!(
        output.status.success(),
        "Git could not establish live evidence provenance: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    String::from_utf8(output.stdout)
        .expect("Git provenance output must be UTF-8")
        .trim()
        .to_string()
}

fn git_blob(repository: &Path, commit: &str, path: &str) -> Vec<u8> {
    let output = Command::new("/usr/bin/git")
        .arg("-C")
        .arg(repository)
        .args(["show", &format!("{commit}:{path}")])
        .output()
        .expect("read committed source for live evidence provenance");
    assert!(
        output.status.success(),
        "Git could not read committed evidence input: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    output.stdout
}

fn receipt_host() -> ReceiptHost {
    ReceiptHost {
        product_name: system_output("/usr/bin/sw_vers", &["-productName"]),
        product_version: system_output("/usr/bin/sw_vers", &["-productVersion"]),
        build_version: system_output("/usr/bin/sw_vers", &["-buildVersion"]),
        process_architecture: system_output("/usr/bin/uname", &["-m"]),
        apple_silicon_capable: system_output("/usr/sbin/sysctl", &["-n", "hw.optional.arm64"])
            == "1",
    }
}

fn system_output(program: &str, args: &[&str]) -> String {
    let output = Command::new(program)
        .args(args)
        .output()
        .unwrap_or_else(|error| panic!("run {program} for live evidence provenance: {error}"));
    assert!(
        output.status.success(),
        "{program} could not establish live evidence provenance: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    let value = String::from_utf8(output.stdout)
        .expect("system provenance output must be UTF-8")
        .trim()
        .to_string();
    assert!(!value.is_empty(), "{program} returned empty provenance");
    value
}

fn unix_time_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock must be after Unix epoch")
        .as_millis()
        .try_into()
        .expect("current Unix time must fit in u64 milliseconds")
}

fn assert_required_variants(matrix: &Matrix, requirement: &str, expected: &[&str]) {
    let case = matrix
        .cases
        .iter()
        .find(|case| case.requirement == requirement)
        .unwrap_or_else(|| panic!("missing matrix requirement: {requirement}"));
    assert_eq!(
        case.required_variants, expected,
        "incorrect required variants for {requirement}"
    );
}

fn helper_evidence_present(command: &str, native_dir: &Path, evidence_file: &Path) -> bool {
    if matches!(command, "permission-monitor" | "display-monitor") {
        return fs::read_dir(native_dir).ok().is_some_and(|entries| {
            entries
                .filter_map(Result::ok)
                .any(|entry| entry.path().is_file())
        });
    }
    if matches!(command, "preflight" | "lifecycle-probe") {
        return evidence_file.is_file();
    }
    native_dir.join("wrapper-validation.plist").is_file()
        && native_dir.join("target.jsonl").is_file()
        && native_dir.join("harness.jsonl").is_file()
}

fn evidence_directory(repository: &Path, case_id: &str) -> PathBuf {
    if let Some(path) = env::var_os("AMC_MACOS_ACCEPTANCE_EVIDENCE_DIR") {
        return PathBuf::from(path);
    }
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock must be after Unix epoch")
        .as_millis();
    repository
        .join("test-results/macos-target-safety")
        .join(format!("{case_id}-{timestamp}"))
}
