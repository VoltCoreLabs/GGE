//! End-to-end output contract for the binary the user actually runs, using its own WARP device.
#![cfg(all(windows, target_arch = "x86_64"))]
use std::{
    fs,
    io::Cursor,
    path::Path,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};
const EXE: &str = env!("CARGO_BIN_EXE_gge-test-harness");
const NAMES: [&str; 3] = [
    "01-camera-a-key.png",
    "02-camera-b-key.png",
    "03-camera-b-raking.png",
];

fn run(path: &Path) -> std::process::Output {
    Command::new(EXE)
        .args(["--warp", "--offscreen-only", "--export-scene"])
        .arg(path)
        .output()
        .unwrap()
}
fn decode(bytes: &[u8]) -> (Vec<u8>, String) {
    let mut r = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
    assert_eq!(
        r.info().srgb,
        Some(png::SrgbRenderingIntent::RelativeColorimetric)
    );
    let source = r
        .info()
        .uncompressed_latin1_text
        .iter()
        .find(|c| c.keyword == "Source")
        .unwrap()
        .text
        .clone();
    let mut rgba = vec![0; r.output_buffer_size().unwrap()];
    let info = r.next_frame(&mut rgba).unwrap();
    assert_eq!(
        (info.width, info.height, info.color_type, info.bit_depth),
        (64, 64, png::ColorType::Rgba, png::BitDepth::Eight)
    );
    (rgba, source)
}
fn witness(image: &[u8], x: usize, y: usize, expected: [u8; 4]) {
    let at = (y * 64 + x) * 4;
    let c = &image[at..at + 4];
    assert!(
        c[..3].iter().zip(expected).all(|(v, t)| v.abs_diff(t) <= 1) && c[3] == expected[3],
        "wrong pixel at ({x},{y}):{c:?}, expected {expected:?}"
    );
}
#[test]
fn cli_exports_current_camera_and_relight_then_refuses_existing_directory_and_paths() {
    let root = std::env::temp_dir().join(format!(
        "gge-own-scene-export-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap(); // If not new, fail before interacting with the path.
    let folder = root.join("native");
    let plain = Command::new(EXE)
        .args(["--warp", "--offscreen-only"])
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(plain.status.success());
    assert!(!String::from_utf8_lossy(&plain.stdout).contains("PASS synthetic-scene-export"));
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    let first = run(&folder);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert!(
        String::from_utf8_lossy(&first.stdout).contains("PASS synthetic-scene-export frames=3")
    );
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 3);
    let files = NAMES.map(|n| fs::read(folder.join(n)).unwrap());
    let images = files.each_ref().map(|b| decode(b));
    let [a, b, c] = &images;
    assert!(a.1.contains(
        "frame=1; submission=1; tick=0/60; camera=0.000000,0.000000,0.000000; lamp=key;"
    ));
    assert!(b.1.contains(
        "frame=2; submission=2; tick=1/60; camera=0.375000,0.250000,0.000000; lamp=key;"
    ));
    assert!(c.1.contains(
        "frame=2; submission=3; tick=1/60; camera=0.375000,0.250000,0.000000; lamp=raking;"
    ));
    for (rgba, _) in &images {
        witness(rgba, 0, 0, [49, 71, 99, 0]);
    }
    // Asymmetric top/bottom witnesses separate vertical inversion from the reported camera change.
    witness(&a.0, 32, 8, [184, 238, 149, 255]);
    witness(&a.0, 32, 42, [90, 195, 236, 255]);
    witness(&b.0, 32, 8, [49, 71, 99, 0]);
    witness(&b.0, 32, 42, [253, 157, 101, 255]);
    witness(&b.0, 32, 54, [90, 195, 236, 255]);
    witness(&c.0, 32, 54, [74, 162, 198, 255]);
    assert!(
        b.0.as_chunks::<4>()
            .0
            .iter()
            .zip(c.0.as_chunks::<4>().0)
            .all(|(b, c)| b[3] == c[3])
    );
    let repeated = run(&folder);
    assert!(!repeated.status.success());
    assert!(String::from_utf8_lossy(&repeated.stderr).contains("already exists"));
    assert_eq!(NAMES.map(|n| fs::read(folder.join(n)).unwrap()), files);
    let missing_parent = run(&root.join("missing").join("export"));
    assert!(!missing_parent.status.success());
    assert!(!root.join("missing").exists());
    let traversal = run(&root.join("native").join("..").join("escaped"));
    assert!(!traversal.status.success());
    assert!(!root.join("escaped").exists());
    for name in NAMES {
        fs::remove_file(folder.join(name)).unwrap();
    }
    fs::remove_dir(&folder).unwrap();
    fs::remove_dir(&root).unwrap();
}
