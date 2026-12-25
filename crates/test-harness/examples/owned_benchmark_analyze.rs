//! Offline structural audit of one untrusted owned benchmark CSV, stdin only.
//! No device, filesystem path, network, game, FPS or performance acceptance.
#![forbid(unsafe_code)]
#[path = "owned_benchmark_analyze/receipt.rs"]
mod receipt;
#[cfg(test)]
#[path = "owned_benchmark_analyze/tests.rs"]
mod tests;

use std::io::{self, Read, Write};

fn main() -> std::process::ExitCode {
    if std::env::args_os().len() != 1 {
        eprintln!("owned benchmark analyzer: one raw v1 CSV on stdin; no arguments");
        return std::process::ExitCode::FAILURE;
    }
    let mut input = Vec::new();
    if io::stdin()
        .lock()
        .take((receipt::MAX_INPUT_BYTES + 1) as u64)
        .read_to_end(&mut input)
        .is_err()
    {
        eprintln!("owned benchmark analyzer: input read failed");
        return std::process::ExitCode::FAILURE;
    }
    let mut output = io::BufWriter::new(io::stdout().lock());
    match receipt::analyze(&input, &mut output) {
        Ok(summary) if output.flush().is_ok() => {
            eprintln!(
                "Imported unverified CSV: {}/{} submitted rows; {}/{} raw paired GPU intervals; {}/{} eligible paired arithmetic rows. No performance/FPS or game proof.",
                summary.submitted,
                summary.pairs * 2,
                summary.raw_valid_pairs,
                summary.pairs,
                summary.delta_pairs,
                summary.pairs
            );
            if summary.delta_pairs == 0 {
                std::process::ExitCode::from(2)
            } else {
                std::process::ExitCode::SUCCESS
            }
        }
        Ok(_) => {
            eprintln!("owned benchmark analyzer: output flush failed");
            std::process::ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("owned benchmark analyzer: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
