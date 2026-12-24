// Release Windows builds are GUI applications; retain the console for debug diagnostics.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() {
    #[cfg(windows)]
    if std::env::args_os().nth(1).as_deref()
        == Some(std::ffi::OsStr::new(
            auto_macro_clicker_lib::TEXT_READER_ARGUMENT,
        ))
    {
        auto_macro_clicker_lib::run_text_reader();
        return;
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--amc-build-identity")) {
        println!("{}", auto_macro_clicker_lib::build_identity_json());
        return;
    }
    auto_macro_clicker_lib::run();
}
