//! Actual owned v2 independent bounce / skylight gates on one checked recipe.
use super::*;
use gge_presets::{EffectQuality, QualityTier};
use gge_shader_pack::diffuse;
use gge_test_harness::owned_effect_intent::{DiffuseControls, Prepared, Refusal, joint_diffuse};
use owned_intent_support::{Owner, ProofError, consume, preset, raw};
use std::io::Write;
#[test]
fn actual_validated_joint_diffuse_gates_owned_graph_consumer() {
    run_joint_diffuse(false, true);
}
#[allow(
    clippy::too_many_arguments,
    reason = "reuse existing owner, native graph, chart and state instead of duplicate setup"
)]
pub(super) fn run(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    arena: &OwnedResources,
    ts: [Ticket; 16],
    epoch: GraphEpoch,
    graph: &mut GraphExecutor<'_>,
    gather_cb: &ID3D11Buffer,
    resolve_cb: &ID3D11Buffer,
    inputs: [&Input; 3],
    host: &Input,
    initial: &Chart,
    host_pixels: &[[f32; 4]],
    before: ([usize; 11], usize, usize),
) {
    let extent = [W, H];
    let qualify = || Owner::qualify(d, c, epoch, extent, inputs.map(|v| (&v.texture, &v.srv)));
    let owner = qualify();
    let projection = gge_shader_pack::ao::Projection {
        near: NEAR,
        far: FAR,
        tan_half_fov: TAN,
    };
    let controls = DiffuseControls {
        radius_m: RADIUS,
        thickness_m: THICK,
        bounce_strength: 1.,
        sky_strength: 1.,
        sky_only_quality: diffuse::Quality::Balanced,
    };
    let consumer = input(d, &vec![[-7.; 4]; PIXELS]);
    let out = texture(arena, ts[15]);
    let NativeView::Texture { uav: Some(uav), .. } = arena.view(ts[15]).unwrap().native else {
        panic!()
    };
    unsafe {
        c.ClearUnorderedAccessViewFloat(uav, &[7., 8., 9., 10.]);
    }
    let mut last = 0;
    let mut session = None;
    let mut revision = 0;
    let mut prior_cfg = None;
    let mut active = 0;
    let mut previous_output = raw(&four(d, c, out));
    let mut first_sky = None;
    for (n, (master, bounce, sky, q, mask, kernel)) in [
        (false, true, true, EffectQuality::High, 0, [0, 0]),
        (true, true, true, EffectQuality::Medium, 3, [8, 2]),
        (true, true, false, EffectQuality::Low, 1, [4, 2]),
        (true, false, true, EffectQuality::High, 2, [8, 2]),
        (true, false, true, EffectQuality::Low, 2, [8, 2]),
        (true, true, true, EffectQuality::High, 3, [8, 4]),
        (true, false, false, EffectQuality::Medium, 0, [0, 0]),
    ]
    .into_iter()
    .enumerate()
    {
        let sub = n as u64 + 1;
        let cfg = preset(master, false, bounce, sky, q, QualityTier::Balanced);
        let proof = owner.stamp(sub);
        if sub == 2 {
            let prior_pixels = raw(&four(d, c, &consumer.texture));
            assert_eq!(
                joint_diffuse(&cfg, None, controls),
                Err(Refusal::MissingGeometry)
            );
            assert_eq!(
                owner.frame(owner.stamp(1), sub, last, extent, projection),
                Err(ProofError::Stale)
            );
            let (fd, fc) = device();
            let other = [
                input(&fd, &initial.base),
                input(&fd, &initial.direct),
                input(&fd, &initial.aperture),
            ];
            let foreign = Owner::qualify(
                &fd,
                &fc,
                epoch,
                extent,
                std::array::from_fn(|i| (&other[i].texture, &other[i].srv)),
            );
            assert_eq!(
                owner.frame(foreign.stamp(sub), sub, last, extent, projection),
                Err(ProofError::Foreign)
            );
            let geometry = owner.frame(proof, sub, last, extent, projection).unwrap();
            assert_eq!(
                joint_diffuse(
                    &cfg,
                    Some(geometry),
                    DiffuseControls {
                        sky_strength: -f32::MIN_POSITIVE,
                        ..controls
                    }
                ),
                Err(Refusal::InvalidControls)
            );
            assert_eq!(raw(&four(d, c, out)), previous_output);
            assert_eq!(raw(&four(d, c, &consumer.texture)), prior_pixels);
            assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (0, 0));
        }
        let geometry = (mask != 0).then(|| {
            qualify()
                .frame(proof, sub, last, extent, projection)
                .unwrap()
        });
        let which = match joint_diffuse(&cfg, geometry, controls).unwrap() {
            Prepared::Original => {
                assert_eq!(mask, 0);
                OFF
            }
            Prepared::Active(frame) => {
                assert_eq!(frame.settings.lane_mask(), mask);
                assert_eq!(frame.settings.quality.kernel(), kernel);
                let bytes = frame.gather_constants().unwrap();
                let words = bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|v| u32::from_le_bytes(*v))
                    .collect::<Vec<_>>();
                let mut expected = gather_wire(mask);
                expected[10..].copy_from_slice(&kernel);
                assert_eq!(words, expected);
                graph.invalidate_history().unwrap();
                update(c, gather_cb, &words);
                update(c, resolve_cb, &resolve_wire(false, mask));
                active += 1;
                COLD
            }
        };
        let native = bindings(graph.plan(which).unwrap(), epoch, sub, inputs, ts, 0);
        let expected = if mask == 0 { &inputs[0].texture } else { out };
        {
            let receipt = unsafe {
                graph.execute_frame(which, epoch, sub, (mask != 0).then_some(arena), &native)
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
                mask == 0,
                expected,
                &consumer.texture,
                session,
            ));
        }
        let copied = raw(&four(d, c, &consumer.texture));
        assert_eq!(copied, raw(&four(d, c, expected)));
        if mask == 0 {
            assert_eq!(copied, raw(&initial.base));
            assert_eq!(raw(&four(d, c, out)), previous_output);
        } else {
            check_frame_kernel(d, c, arena, ts, 0, 0, mask, initial, None, kernel);
            if sub == 4 {
                first_sky = Some(copied.clone());
            }
            if sub == 5 {
                assert_eq!(
                    first_sky.as_ref().unwrap(),
                    &copied,
                    "disabled SSGI quality cannot change sky-only kernel"
                );
            }
            previous_output = copied;
        }
        assert_eq!(
            (graph.issued_dispatches(), graph.issued_draws()),
            (active * 3, active)
        );
        for (src, want) in
            inputs
                .into_iter()
                .zip([&initial.base, &initial.direct, &initial.aperture])
        {
            assert_eq!(raw(&four(d, c, &src.texture)), raw(want));
        }
        assert_eq!(raw(&four(d, c, &host.texture)), raw(host_pixels));
        assert_eq!(state(c), before);
        last = sub;
        if prior_cfg.as_ref() != Some(&cfg) {
            revision += 1;
            prior_cfg = Some(cfg);
        }
    }
    assert_eq!((last, revision, active), (7, 7, 5));
    assert_eq!(
        owner.frame(owner.stamp(last), last, last, extent, projection),
        Err(ProofError::Stale)
    );
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout,"OWNED_JOINT_DIFFUSE_INTENT_OK active=5 original=2 bounce_sky_independent=1 shared_kernel=1 revision=7 scope=owned_WARP_no_game").unwrap();
    stdout.flush().unwrap();
}
