use std::{env, fs, path::Path, process::ExitCode};

use xtask::{parse_ledger, report};

fn main() -> ExitCode {
    if !env::args_os().skip(1).eq([std::ffi::OsStr::new("status")]) {
        eprintln!("Usage: cargo xtask status");
        return ExitCode::from(2);
    }
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs");
    match fs::read_to_string(docs.join("status.md"))
        .map_err(|e| format!("Cannot read docs/status.md: {e}"))
        .and_then(|s| parse_ledger(&s))
    {
        Ok(counts) => {
            println!("{}", report(&counts));
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("Invalid GGE task ledger: {e}");
            ExitCode::FAILURE
        }
    }
}
