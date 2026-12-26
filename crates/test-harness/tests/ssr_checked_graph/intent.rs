//! Actual owned v2 SSR quality, using the existing native graph and chart.
use super::*;
use gge_presets::{EffectQuality, QualityTier};
use gge_test_harness::owned_effect_intent::{Prepared, ReflectionControls, Refusal, reflections};
use owned_intent_support::{Owner, ProofError, consume, preset, raw};
use std::io::Write;
#[test]
fn actual_validated_ssr_quality_owned_graph_consumer() {
    run_ssr_profile(false, true);
}
#[allow(
    clippy::too_many_arguments,
    reason = "reuse existing owner, native graph, chart and state instead of duplicate setup"
)]
pub(super) fn run(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    arena: &OwnedResources,
    ts: [Ticket; 14],
    epoch: GraphEpoch,
    graph: &mut GraphExecutor<'_>,
    trace_cb: &ID3D11Buffer,
    base: &Input,
    host: &Input,
    initial: &[[f32; 4]],
    host_pixels: &[[f32; 4]],
    before: ([usize; 11], usize, usize),
) {
    let extent = [W, H];
    let qualify = || Owner::qualify(d, c, epoch, extent, [(&base.texture, &base.srv)]);
    let owner = qualify();
    let projection = gge_shader_pack::ao::Projection {
        near: NEAR,
        far: FAR,
        tan_half_fov: TAN,
    };
    let controls = ReflectionControls {
        distance_m: 8.,
        thickness_m: 0.25,
        strength: 1.,
    };
    let consumer = input(d, &vec![[-7.; 4]; PIXELS]);
    let out = texture(arena, ts[13]);
    // Existing setup starts with untouched optional outputs; seed only the
    // observed output so OFF/no-work has an exact initialized sentinel.
    let NativeView::Texture { uav: Some(uav), .. } = arena.view(ts[13]).unwrap().native else {
        panic!()
    };
    unsafe {
        c.ClearUnorderedAccessViewFloat(uav, &[7., 8., 9., 10.]);
    }
    let mut session = None;
    let mut last = 0;
    let mut previous_output = raw(&four(d, c, out));
    let mut active = 0;
    let mut revision = 0;
    let mut prior_cfg = None;
    let mut low_vs_high = None;
    for (n, (master, enabled, q, tier, steps)) in [
        (false, true, EffectQuality::High, QualityTier::Ultra, 0),
        (true, true, EffectQuality::Low, QualityTier::Ultra, 16),
        (
            true,
            true,
            EffectQuality::Medium,
            QualityTier::Performance,
            32,
        ),
        (true, true, EffectQuality::High, QualityTier::Balanced, 64),
        (true, true, EffectQuality::High, QualityTier::Ultra, 64),
        (true, false, EffectQuality::High, QualityTier::Ultra, 0),
    ]
    .into_iter()
    .enumerate()
    {
        let sub = n as u64 + 1;
        let cfg = preset(master, enabled, false, false, q, tier);
        let proof = owner.stamp(sub);
        if sub == 2 {
            let original_consumer = raw(&four(d, c, &consumer.texture));
            assert_eq!(
                reflections(&cfg, None, controls),
                Err(Refusal::MissingGeometry)
            );
            assert_eq!(
                owner.frame(owner.stamp(1), sub, last, extent, projection),
                Err(ProofError::Stale)
            );
            let (foreign_d, foreign_c) = device();
            let foreign_input = input(&foreign_d, initial);
            let foreign = Owner::qualify(
                &foreign_d,
                &foreign_c,
                epoch,
                extent,
                [(&foreign_input.texture, &foreign_input.srv)],
            );
            assert_eq!(
                owner.frame(foreign.stamp(sub), sub, last, extent, projection),
                Err(ProofError::Foreign)
            );
            let geometry = owner.frame(proof, sub, last, extent, projection).unwrap();
            assert!(matches!(
                reflections(
                    &cfg,
                    Some(geometry),
                    ReflectionControls {
                        thickness_m: f32::NAN,
                        ..controls
                    }
                ),
                Err(Refusal::InvalidFrame(_))
            ));
            assert_eq!(raw(&four(d, c, out)), previous_output);
            assert_eq!(raw(&four(d, c, &consumer.texture)), original_consumer);
            assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (0, 0));
        }
        let geometry = (steps != 0).then(|| {
            qualify()
                .frame(proof, sub, last, extent, projection)
                .unwrap()
        });
        let prepared = reflections(&cfg, geometry, controls).unwrap();
        let which = match prepared {
            Prepared::Original => {
                assert_eq!(steps, 0);
                OFF
            }
            Prepared::Active(frame) => {
                assert_eq!(frame.settings.quality.steps(), steps);
                let bytes = frame.trace_constants().unwrap();
                let words = bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|v| u32::from_le_bytes(*v))
                    .collect::<Vec<_>>();
                let mut expected = trace_wire();
                expected[10] = steps;
                assert_eq!(words, expected);
                graph.invalidate_history().unwrap();
                update(c, trace_cb, &words);
                active += 1;
                COLD
            }
        };
        let bindings = bindings(graph.plan(which).unwrap(), epoch, sub, base, ts, 0);
        let expected = if steps == 0 { &base.texture } else { out };
        {
            let receipt = unsafe {
                graph.execute_frame(which, epoch, sub, (steps != 0).then_some(arena), &bindings)
            }
            .unwrap();
            session = Some(consume(
                d,
                c,
                extent,
                &receipt,
                epoch,
                which,
                sub,
                steps == 0,
                expected,
                &consumer.texture,
                session,
            ));
        }
        let copied = raw(&four(d, c, &consumer.texture));
        assert_eq!(copied, raw(&four(d, c, expected)));
        if steps == 0 {
            assert_eq!(copied, raw(initial));
            assert_eq!(raw(&four(d, c, out)), previous_output);
        } else {
            check_frame_steps(d, c, arena, ts, 0, 0, initial, None, steps);
            if steps == 16 {
                low_vs_high = Some(copied.clone());
            }
            if sub == 4 {
                assert_ne!(
                    low_vs_high.as_ref().unwrap(),
                    &copied,
                    "actual sample budget changes reflection output"
                );
            }
            if sub == 5 {
                assert_eq!(
                    previous_output, copied,
                    "unrelated tier must not change explicit SSR quality"
                );
            }
            previous_output = copied;
        }
        assert_eq!(
            (graph.issued_dispatches(), graph.issued_draws()),
            (active * 3, active)
        );
        assert_eq!(raw(&four(d, c, &base.texture)), raw(initial));
        assert_eq!(raw(&four(d, c, &host.texture)), raw(host_pixels));
        assert_eq!(state(c), before);
        last = sub;
        if prior_cfg.as_ref() != Some(&cfg) {
            revision += 1;
            prior_cfg = Some(cfg);
        }
    }
    assert_eq!((last, revision, active), (6, 6, 4));
    assert_eq!(
        owner.frame(owner.stamp(last), last, last, extent, projection),
        Err(ProofError::Stale)
    );
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout,"OWNED_SSR_VALIDATED_QUALITY_OK steps=16,32,64 active=4 original=2 revision=6 scope=owned_WARP_no_game").unwrap();
    stdout.flush().unwrap();
}
