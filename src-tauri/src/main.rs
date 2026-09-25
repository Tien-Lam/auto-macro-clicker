fn main() {
    if std::env::args_os().nth(1).as_deref()
        == Some(std::ffi::OsStr::new("--amc-build-identity"))
    {
        println!("{}", auto_macro_clicker_lib::build_identity_json());
        return;
    }
    auto_macro_clicker_lib::run();
}
