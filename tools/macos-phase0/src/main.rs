use std::process::ExitCode;

#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "macos")]
fn main() -> ExitCode {
    match macos::run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("macOS Phase 0 harness failed: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn main() -> ExitCode {
    eprintln!("the macOS Phase 0 harness only runs on macOS");
    ExitCode::FAILURE
}
