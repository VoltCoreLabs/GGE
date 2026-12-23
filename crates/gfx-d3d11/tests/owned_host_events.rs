#![cfg(all(windows, target_arch = "x86_64"))]
#[path = "../examples/owned_host_events/native.rs"]
mod fixture;
fn qualify(hw: bool) {
    let base = fixture::run(hw, false);
    let observed = fixture::run(hw, true);
    for r in [&base, &observed] {
        assert_eq!(r.bytes, 4 * (37 * 19 + 61 * 29));
        assert!(r.statuses.iter().all(|s| matches!(*s, "S_OK" | "OCCLUDED")));
    }
    assert_eq!((base.callbacks, observed.callbacks), (0, 3));
}
#[test]
fn warp_observer_preserves_pixels_across_real_resize_and_presents() {
    qualify(false);
}
#[test]
#[ignore = "requires an explicitly available physical D3D11 FL11 device"]
fn hardware_observer_preserves_pixels_across_real_resize_and_presents() {
    qualify(true);
}
