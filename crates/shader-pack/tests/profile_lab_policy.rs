#[path = "profile_lab_support/policy.rs"]
mod policy;
use policy::{Effect, Profile, Tier};
#[test]
fn profiles_have_closed_scope_and_explicit_nonperformance_bounds() {
    let mut names = std::collections::BTreeSet::new();
    for p in Profile::ALL {
        assert!(names.insert(p.name()));
    }
    assert_eq!(names.len(), 4);
    for e in Effect::ALL {
        let n = Profile::Natural.plan(e);
        let l = Profile::Performance.plan(e);
        let b = Profile::Balanced.plan(e);
        let h = Profile::Quality.plan(e);
        if matches!(e, Effect::HdrPost | Effect::CloudVolume) {
            assert_eq!([n, l, b, h], [None; 4]);
            continue;
        }
        let [n, l, b, h] = [n, l, b, h].map(Option::unwrap);
        assert!(!e.name().is_empty());
        assert_eq!(n.bound, b.bound);
        assert_eq!(l.primary, b.primary);
        assert_eq!(b.primary, h.primary);
        assert_eq!(l.secondary, b.secondary);
        assert_eq!(b.secondary, h.secondary);
        assert!(l.primary.is_none_or(|x| x == 1.));
        assert!(n.primary.is_none_or(|x| (0.5..1.).contains(&x)));
        for p in [n, l, b, h] {
            assert!(p.secondary.is_none_or(|x| (0.5..=1.).contains(&x)));
            assert!(matches!(p.bound.dispatches, 1 | 3));
        }
        if matches!(e, Effect::Material | Effect::Weather) {
            assert_eq!([n.tier, l.tier, b.tier, h.tier], [Tier::Fixed; 4]);
        } else {
            assert_eq!(
                [n.tier, l.tier, b.tier, h.tier],
                [Tier::Balanced, Tier::Low, Tier::Balanced, Tier::High]
            );
            assert!(!l.tier.name().is_empty());
            if matches!(e, Effect::Ao | Effect::Diffuse) {
                assert_eq!(
                    [
                        l.bound.kernel_taps,
                        b.bound.kernel_taps,
                        h.bound.kernel_taps
                    ],
                    [8, 16, 32]
                );
            } else {
                assert_eq!(
                    [
                        l.bound.march_steps_per_ray,
                        b.bound.march_steps_per_ray,
                        h.bound.march_steps_per_ray
                    ],
                    [16, 32, 64]
                );
            }
        }
        if e == Effect::Weather {
            assert_eq!([n, l, b, h], [n; 4]);
        }
    }
    assert_eq!(
        Profile::Quality
            .plan(Effect::Ssr)
            .unwrap()
            .bound
            .refinements_per_ray,
        5
    );
    assert_eq!(
        Profile::Quality
            .plan(Effect::Contact)
            .unwrap()
            .bound
            .refinements_per_ray,
        4
    );
    assert_eq!(Profile::Quality.plan(Effect::Water).unwrap().bound.rays, 2);
    assert_eq!(
        Profile::Quality
            .plan(Effect::Fog)
            .unwrap()
            .bound
            .medium_intervals,
        2
    );
    assert_eq!(
        Profile::Quality
            .plan(Effect::Diffuse)
            .unwrap()
            .bound
            .visibility_probes_per_tap,
        3
    );
}
