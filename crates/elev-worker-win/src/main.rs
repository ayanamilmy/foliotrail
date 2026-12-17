#![cfg_attr(windows, windows_subsystem = "windows")]
fn main() -> std::process::ExitCode {
    #[cfg(windows)]
    if let [flag, path] = std::env::args().skip(1).collect::<Vec<_>>().as_slice() {
        if flag == "--mkdir" && os_win::elevation::create_confirmed(path).is_ok() {
            return std::process::ExitCode::SUCCESS;
        }
    }
    std::process::ExitCode::FAILURE
}
