#[cfg(all(windows, target_arch = "x86_64"))]
mod native;
#[cfg(all(windows, target_arch = "x86_64"))]
fn main() {
    let args: Vec<_> = std::env::args().skip(1).take(2).collect();
    let hw = match args.as_slice() {
        [s] if s == "--hardware" => true,
        [s] if s == "--warp" => false,
        _ => {
            eprintln!("Usage: owned_host_events --hardware | --warp (own fixture only)");
            std::process::exit(2)
        }
    };
    let base = native::run(hw, false);
    let observed = native::run(hw, true);
    assert_eq!(base.bytes, observed.bytes);
    assert_eq!(base.callbacks, 0);
    assert_eq!(observed.callbacks, 3);
    println!(
        "own hidden fixture backend={} baseline_present={:?} observed_present={:?} bytes_compared_per_run={} callbacks={}; each native status is independent of callbacks, no display or game claim",
        if hw { "hardware" } else { "warp" },
        base.statuses,
        observed.statuses,
        observed.bytes,
        observed.callbacks
    );
}
#[cfg(not(all(windows, target_arch = "x86_64")))]
fn main() {
    eprintln!("Windows x64 is required");
    std::process::exit(2);
}
