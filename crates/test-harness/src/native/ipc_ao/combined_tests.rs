//! Compact real same-user combined witness, no separate named test/endpoint.
use super::super::{Options, OwnedServer, RuntimeOwner, with_combined};
use super::{config, exchange, oracle};
use gge_ipc::protocol::{Availability, Command, ConfigDocument, ErrorCode, Reply};
use gge_presets::EffectId;
use gge_test_harness::owned_ao::{
    PIXELS, W,
    combined::{
        Lab, MeterMode, OwnedFrameOffer, OwnedUnavailableReason, Pixels, Route, Submission,
    },
};
#[path = "../../../tests/common/g01_oracle.rs"]
mod g01;
fn post_config(master: bool, ao: bool, strength: f64, post: bool, tone: &str) -> ConfigDocument {
    let base = config(master, ao, strength);
    let mut value: serde_json::Value =
        serde_json::from_slice(&base.preset().to_json().unwrap()).unwrap();
    value["effects"]["post"] = serde_json::json!({"enabled":post,"tone_mapping":tone});
    ConfigDocument::from_json(&serde_json::to_vec(&value).unwrap()).unwrap()
}
fn bytes(p: &Pixels) -> Vec<u8> {
    match p {
        Pixels::Linear(p) => p.iter().flatten().flat_map(|x| x.to_le_bytes()).collect(),
        Pixels::Encoded(p) => p.iter().flatten().copied().collect(),
    }
}
#[derive(Default)]
struct Proof {
    first: [Option<Submission>; 8],
    previous: Option<(Option<u32>, u64, f64)>,
    last_bytes: Vec<u8>,
    warm: [usize; 2],
    shifted: usize,
    adapted: usize,
    refused: usize,
}
impl Proof {
    fn step(&mut self, lab: &mut Lab<'_>, owner: &mut RuntimeOwner) {
        self.step_offer(lab, owner, None);
    }
    fn step_offer(
        &mut self,
        lab: &mut Lab<'_>,
        owner: &mut RuntimeOwner,
        offer: Option<OwnedFrameOffer>,
    ) {
        let storage_before = lab.arena_stats();
        let before = (
            owner.submitted_frames(),
            owner.revision(),
            lab.counts(),
            lab.latest(),
        );
        let result = match offer {
            Some(offer) => lab.submit_frame_with_owned_offer(owner, offer),
            None => lab.submit_frame(owner),
        };
        let receipt = match result {
            Ok(r) => r,
            Err(e) if e.is_request_refusal() => {
                assert_eq!(
                    (
                        owner.submitted_frames(),
                        owner.revision(),
                        lab.counts(),
                        lab.latest()
                    ),
                    before
                );
                assert_eq!(bytes(lab.readback().unwrap().pixels()), self.last_bytes);
                assert_eq!(lab.arena_stats(), storage_before);
                self.refused += 1;
                return;
            }
            Err(e) => panic!("actual combined owner failure {e:?}"),
        };
        assert_eq!(
            (receipt.frame(), receipt.revision()),
            (before.0 + 1, owner.revision())
        );
        if offer.is_none() {
            assert_eq!(receipt.ao_unavailable(), None);
            assert_eq!(receipt.g01_unavailable(), None);
        }
        let route = receipt.route();
        let ao = route.ao_strength();
        let auto = route.meter();
        assert_eq!(
            lab.counts(),
            (
                before.2.0 + 3 * u64::from(ao.is_some()) + 2 * u64::from(auto.is_some()),
                before.2.1 + u64::from(ao.is_some()) + u64::from(auto.is_some())
            )
        );
        let capture = lab.readback().unwrap();
        assert_eq!(capture.receipt(), receipt);
        let scale = [1., 0.5, 2.][((receipt.frame() - 1) % 3) as usize];
        let base = 0.52847f32 * scale;
        let ambient = 0.3f32 * scale;
        let original = [base, base, base, 0.7];
        let hdr = match (capture.exposure(), capture.pixels()) {
            (Some(e), Pixels::Encoded(_)) => e.hdr(),
            (None, Pixels::Linear(p)) => p,
            _ => panic!("wrong native consumer format"),
        };
        assert_eq!(hdr.len(), PIXELS);
        if let Some(strength) = ao {
            let depth = capture.depth().unwrap();
            assert_eq!(depth.len(), PIXELS);
            let mut positive = 0;
            for (i, p) in hdr.iter().enumerate() {
                let (x, y) = (i % W as usize, i / W as usize);
                let sky = y < 3;
                let caster = (12..=17).contains(&x) && (8..=18).contains(&y);
                if sky {
                    assert_eq!(depth[i], 1.);
                } else {
                    assert!((oracle::z64(depth[i]) - if caster { 3.45 } else { 4. }).abs() < 2e-4);
                }
                let (factor, _) = oracle::expected(i, depth, strength);
                let want = [f64::from(base) - f64::from(ambient) * (1. - factor[0]); 4];
                oracle::close(
                    *p,
                    [want[0], want[1], want[2], f64::from(original[3])],
                    3e-4,
                );
                assert_eq!(p[3].to_bits(), original[3].to_bits());
                if p[0] < base - 0.0001 {
                    positive += 1;
                }
            }
            assert!(positive > 0);
        } else {
            assert!(
                capture.depth().is_none()
                    && hdr
                        .iter()
                        .all(|p| p.map(f32::to_bits) == original.map(f32::to_bits))
            );
        }
        if let Some(mode) = auto {
            let e = capture.exposure().unwrap();
            let bits = ao.map(f32::to_bits);
            let prior = self
                .previous
                .filter(|(same, frame, _)| {
                    *same == bits && frame.checked_add(1) == Some(receipt.frame())
                })
                .map(|(_, _, ev)| ev);
            assert_eq!(
                mode,
                if prior.is_some() {
                    MeterMode::Warm
                } else {
                    MeterMode::Cold
                }
            );
            let bins = g01::hist_reference(hdr);
            assert_eq!(e.bins(), &bins);
            if ao.is_some() && scale == 1. && bins != g01::hist_reference(&vec![original; PIXELS]) {
                self.shifted += 1;
            }
            let want = g01::meter_reference(bins, prior, PIXELS);
            oracle::close(e.meter(), want, 2e-5);
            if let Some(previous) = prior {
                self.warm[usize::from(ao.is_some())] += 1;
                if (want[0] - previous).abs() > 1e-3 && (want[0] - want[1]).abs() > 1e-3 {
                    self.adapted += 1;
                }
            }
            let Pixels::Encoded(p) = capture.pixels() else {
                panic!("actual encoded output")
            };
            assert_eq!(p.len(), PIXELS);
            for (got, h) in p.iter().zip(hdr) {
                let want = g01::preview_reference(*h, want[0]);
                assert!(got[..3].iter().zip(&want).all(|(a, b)| a.abs_diff(*b) <= 1));
                assert_eq!(got[3], want[3]);
            }
            self.previous = Some((bits, receipt.frame(), want[0]));
        } else {
            self.previous = None;
        }
        self.last_bytes = bytes(capture.pixels());
        assert_eq!(lab.arena_stats(), storage_before);
        self.first[receipt.revision() as usize].get_or_insert(receipt);
    }
}
fn expect_offer(
    receipt: Submission,
    route: Route,
    ao: Option<OwnedUnavailableReason>,
    g01: Option<OwnedUnavailableReason>,
) {
    assert_eq!(
        (
            receipt.route(),
            receipt.ao_unavailable(),
            receipt.g01_unavailable()
        ),
        (route, ao, g01)
    );
}
fn profile_witness(lab: &mut Lab<'_>, first: Submission) {
    use gge_ipc::diagnostics::{Backend, ImportedLabReport, RawGpuOutcome};
    use std::io::Write;
    let report = lab.finish_combined_profile().unwrap();
    let progress = report.progress();
    assert!(progress.target_reached() && progress.excluded_ao > 0);
    assert_eq!(report.rows().len(), 2);
    assert_eq!(report.rows()[0].submission(), first);
    let warm = report.rows()[1].submission();
    assert_eq!(
        (warm.frame(), warm.revision()),
        (first.frame() + 1, first.revision())
    );
    assert_eq!(
        warm.route(),
        Route::AoAuto {
            strength: 0.25,
            meter: MeterMode::Warm
        }
    );
    let wire = report.json().unwrap();
    let imported = ImportedLabReport::parse_stdout(&wire).unwrap();
    assert_eq!(imported.adapter().unwrap().backend, Backend::Warp);
    assert_eq!(imported.samples().len(), 12);
    let mut valid = 0;
    for (i, row) in report.rows().iter().copied().enumerate() {
        let lanes = row.passes();
        match row.aggregate() {
            RawGpuOutcome::Interval {
                start_tick,
                end_tick,
                frequency_hz,
            } => {
                valid += 1;
                assert!(start_tick <= end_tick && frequency_hz > 0);
                let mut last = start_tick;
                for lane in lanes {
                    let RawGpuOutcome::Interval {
                        start_tick: a,
                        end_tick: b,
                        frequency_hz: hz,
                    } = lane
                    else {
                        panic!("calibrated actual combined aggregate without all native markers")
                    };
                    assert!(last <= a && a <= b && b <= end_tick && hz == frequency_hz);
                    last = b;
                }
            }
            other => assert_eq!(lanes, [other; 6]),
        }
        // Independent canonical Manager import order vs actual native order.
        for (effect, native, offset) in [(EffectId::G01, 3, 0), (EffectId::G02, 0, 6)] {
            for (pass, &outcome) in lanes[native..native + 3].iter().enumerate() {
                let sample = imported.samples()[offset + i * 3 + pass];
                assert_eq!(
                    (
                        sample.raw.effect,
                        sample.raw.frame_index,
                        sample.raw.pass_index,
                        sample.raw.outcome
                    ),
                    (effect, row.submission().frame(), pass as u8, outcome)
                );
                let elapsed = match sample.raw.outcome {
                    RawGpuOutcome::Interval {
                        start_tick,
                        end_tick,
                        frequency_hz,
                    } => Some(
                        u128::from(end_tick - start_tick) * 1_000_000_000
                            / u128::from(frequency_hz),
                    ),
                    _ => None,
                };
                assert_eq!(sample.elapsed_ns, elapsed);
            }
        }
    }
    let mut out = std::io::stdout().lock();
    report.write_aggregates(&mut out).unwrap();
    writeln!(out,"OWNED_COMBINED_PROFILE_NATIVE captured=2 validated_intervals={valid} imported_passes=12 actual_consumer_ack=true exact_same_owner_cold_warm=true").unwrap();
    out.write_all(b"OWNED_COMBINED_PROFILE_JSON ").unwrap();
    out.write_all(&wire).unwrap();
    out.write_all(b"\n").unwrap();
    out.flush().unwrap();
}
pub(super) fn exercise(options: &Options) {
    with_combined(options,|lab|{
        let (mut owner,handle)=RuntimeOwner::new().unwrap();
        let storage=lab.arena_stats();
        assert!(storage.active);
        assert_eq!((storage.allocations,storage.logical_bytes),(15,101112));
        let mut proof=Proof::default();proof.step(lab,&mut owner);
        assert_eq!(proof.first[0].unwrap().route(),Route::Original);
        lab.start_combined_profile(gge_ipc::diagnostics::Backend::Warp, 2).unwrap();
        let server=OwnedServer::start(handle).unwrap();
        let cases=[
            (post_config(true,true,0.25,false,"neutral"),Route::Ao{strength:0.25}),
            (post_config(true,true,0.25,true,"auto"),Route::AoAuto{strength:0.25,meter:MeterMode::Cold}),
            (post_config(true,true,0.75,true,"auto"),Route::AoAuto{strength:0.75,meter:MeterMode::Cold}),
            (post_config(true,false,0.75,true,"auto"),Route::Auto{meter:MeterMode::Cold}),
            (post_config(true,true,0.75,false,"auto"),Route::Ao{strength:0.75}),
            (post_config(false,true,1.,true,"neutral"),Route::Original),
        ];
        for (i,(cfg,route)) in cases.into_iter().enumerate(){
            let revision=i as u64+1;
            let response=exchange(&mut owner,revision,Command::ApplyConfig{expected_revision:revision-1,config:cfg.clone()},|o|proof.step(lab,o));
            let first=proof.first[revision as usize].unwrap();
            assert_eq!(first.route(),route);
            assert_eq!(response.runtime_revision(),revision);
            assert!(matches!(response.reply(),Reply::AppliedConfig{frame_id,config} if *frame_id==first.frame()&&config==&cfg));
            if route.meter().is_some(){for _ in 0..3{proof.step(lab,&mut owner);}}
            if revision==3{
                let caps=exchange(&mut owner,11,Command::GetCapabilities,|o|proof.step(lab,o));
                assert!(matches!(caps.reply(),Reply::Capabilities{effects} if effects.len()==11&&effects.iter().all(|e|e.availability==Availability::Unavailable&&!e.applied)
                    && [EffectId::G01,EffectId::G02].iter().all(|id|effects.iter().any(|e|e.effect==*id&&e.requested&&e.effective))));
                for (id,invalid) in [(12,post_config(true,true,0.75,true,"neutral")),(13,post_config(true,true,1e-100,true,"auto"))] {
                    let refused=proof.refused;
                    let r=exchange(&mut owner,id,Command::ApplyConfig{expected_revision:3,config:invalid},|o|proof.step(lab,o));
                    assert_eq!(r.runtime_revision(),3);assert!(matches!(r.reply(),Reply::Error{code:ErrorCode::Unavailable}));
                    assert_eq!(proof.refused,refused+1);
                }
                let stale=exchange(&mut owner,14,Command::ApplyConfig{expected_revision:2,config:post_config(false,false,0.,false,"auto")},|o|proof.step(lab,o));
                assert_eq!(stale.runtime_revision(),3);assert!(matches!(stale.reply(),Reply::Error{code:ErrorCode::Conflict}));
            }
        }
        assert!(proof.warm.into_iter().all(|n|n>0)&&proof.shifted>0&&proof.adapted>0);
        // Keep the existing same-user ACK path and independent actual pixel,
        // histogram and meter oracle; the requested both-active preset is
        // unchanged while the exclusive host withholds current inputs/sink.
        let cfg=post_config(true,true,0.75,true,"auto");
        let no_ao=Some(OwnedUnavailableReason::AmbientProducerAbsentThisFrame);
        let no_g01=Some(OwnedUnavailableReason::DisplayConsumerAbsentThisFrame);
        let response=exchange(&mut owner,15,Command::ApplyConfig{expected_revision:6,config:cfg.clone()},|o|proof.step_offer(lab,o,Some(OwnedFrameOffer::WithoutAmbientProducer)));
        let first=proof.first[7].unwrap();
        expect_offer(first,Route::Auto{meter:MeterMode::Cold},no_ao,None);
        assert_eq!(response.runtime_revision(),7);
        assert!(matches!(response.reply(),Reply::AppliedConfig{frame_id,config} if *frame_id==first.frame()&&config==&cfg));
        proof.step_offer(lab,&mut owner,Some(OwnedFrameOffer::WithoutAmbientProducer));
        expect_offer(lab.latest().unwrap(),Route::Auto{meter:MeterMode::Warm},no_ao,None);
        proof.step(lab,&mut owner);
        expect_offer(lab.latest().unwrap(),Route::AoAuto{strength:0.75,meter:MeterMode::Cold},None,None);
        proof.step_offer(lab,&mut owner,Some(OwnedFrameOffer::WithoutDisplayConsumer));
        expect_offer(lab.latest().unwrap(),Route::Ao{strength:0.75},None,no_g01);
        proof.step_offer(lab,&mut owner,Some(OwnedFrameOffer::OriginalOnly));
        expect_offer(lab.latest().unwrap(),Route::Original,no_ao,no_g01);
        let refused=proof.refused;
        let invalid=post_config(true,true,0.75,true,"neutral");
        let r=exchange(&mut owner,16,Command::ApplyConfig{expected_revision:7,config:invalid},|o|proof.step_offer(lab,o,Some(OwnedFrameOffer::OriginalOnly)));
        assert_eq!(r.runtime_revision(),7);
        assert!(matches!(r.reply(),Reply::Error{code:ErrorCode::Unavailable}));
        assert_eq!(proof.refused,refused+1);
        proof.step(lab,&mut owner);
        expect_offer(lab.latest().unwrap(),Route::AoAuto{strength:0.75,meter:MeterMode::Cold},None,None);
        assert_eq!(owner.revision(),7);
        assert_eq!(lab.arena_stats(),storage);
        server.stop().unwrap();
        profile_witness(lab, proof.first[2].unwrap());
        assert_eq!(lab.arena_stats(),storage);
        use std::io::Write;
        writeln!(std::io::stdout().lock(),"OWNED_IPC_AO_AUTO_OK rev={} submitted={} warm_original={} warm_ao={} shifted_hist={} adapted={} refused={} dispatches={} draws={} effects_applied=0",owner.revision(),owner.submitted_frames(),proof.warm[0],proof.warm[1],proof.shifted,proof.adapted,proof.refused,lab.counts().0,lab.counts().1).unwrap();
        Ok(())
    }).unwrap();
}
