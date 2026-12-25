//! Explicit owned-lab binary, sharing the previous example's exact entrypoint.
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "../../tests/support/fixture_report.rs"]
mod fixture_report;
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "../../tests/support/mod.rs"]
mod support;

#[cfg(all(windows, target_arch = "x86_64"))]
fn main() -> std::process::ExitCode {
    fixture_report::entry()
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn main() {
    eprintln!("requires Windows x64 D3D11");
    std::process::exit(2);
}
