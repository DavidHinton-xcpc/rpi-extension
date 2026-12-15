fn main() -> std::process::ExitCode {
    let result = rpi_tui_extension::run_cli(std::env::args_os().skip(1));
    if let Err(error) = result {
        // A terminal hangup may have closed stderr along with stdin.
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "rpi-tui: {error}");
        std::process::ExitCode::FAILURE
    } else {
        std::process::ExitCode::SUCCESS
    }
}
