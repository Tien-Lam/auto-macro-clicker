use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

fn main() {
    embed_git_commit();
    embed_macos_build_class();
    tauri_build::build();
}

fn embed_macos_build_class() {
    println!("cargo:rerun-if-env-changed=AMC_MACOS_BUILD_CLASS");
    if env::var_os("CARGO_FEATURE_MACOS_FINAL_CANDIDATE").is_none() {
        return;
    }
    let build_class =
        env::var("AMC_MACOS_BUILD_CLASS").unwrap_or_else(|_| "local-development".to_string());
    assert!(
        matches!(
            build_class.as_str(),
            "final-candidate" | "local-development"
        ),
        "unsupported macOS native build class"
    );
    println!("cargo:rustc-env=AMC_MACOS_BUILD_CLASS={build_class}");
}

fn embed_git_commit() {
    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default());
    let commit = git_output(&manifest_dir, &["rev-parse", "HEAD"])
        .filter(|value| value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .unwrap_or_else(|| "unavailable".into());
    println!("cargo:rustc-env=AMC_BUILD_GIT_COMMIT={commit}");

    if let Some(git_dir) = git_output(&manifest_dir, &["rev-parse", "--absolute-git-dir"]) {
        println!("cargo:rerun-if-changed={git_dir}/HEAD");
        if let Some(reference) = git_output(&manifest_dir, &["symbolic-ref", "-q", "HEAD"]) {
            println!("cargo:rerun-if-changed={git_dir}/{reference}");
        }
        println!("cargo:rerun-if-changed={git_dir}/packed-refs");
    }
}

fn git_output(repository: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(args)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}
