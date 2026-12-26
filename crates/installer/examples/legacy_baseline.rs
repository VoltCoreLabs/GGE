//! Explicit read-only H2 observation; never launches or changes a game.
#![forbid(unsafe_code)]

#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "legacy_baseline_support/native.rs"]
mod native;
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "legacy_baseline_support/policy.rs"]
mod policy;

fn main() -> std::process::ExitCode {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        let stdin = std::io::stdin();
        let stdout = std::io::stdout();
        let stderr = std::io::stderr();
        let mut input = stdin.lock();
        let mut output = stdout.lock();
        let mut notices = stderr.lock();
        match native::run(
            std::env::args_os().skip(1),
            &mut input,
            &mut output,
            &mut notices,
        ) {
            Ok(true) => std::process::ExitCode::SUCCESS,
            Ok(false) => std::process::ExitCode::from(2),
            Err(message) => {
                drop(notices);
                eprintln!("H2 observation refused: {message}");
                std::process::ExitCode::FAILURE
            }
        }
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        eprintln!("H2 observation requires Windows x64; no files inspected.");
        std::process::ExitCode::FAILURE
    }
}
