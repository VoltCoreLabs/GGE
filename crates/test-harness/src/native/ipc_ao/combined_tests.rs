//! Compact real same-user combined witness, no separate named test/endpoint.
use super::super::{Options, OwnedServer, RuntimeOwner, with_combined};
use super::{config, exchange, oracle};
use gge_ipc::protocol::{Availability, Command, ConfigDocument, ErrorCode, Reply};
use gge_presets::EffectId;
use gge_test_harness::owned_ao::{
    PIXELS, W,
    combined::{Lab, MeterMode, Pixels, Route, Submission},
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
    first: [Option<Submission>; 7],
    previous: Option<(Option<u32>, u64, f64)>,
    last_bytes: Vec<u8>,
    warm: [usize; 2],
    shifted: usize,
    adapted: usize,
    refused: usize,
}
impl Proof {
    fn step(&mut self, lab: &mut Lab<'_>, owner: &mut RuntimeOwner) {
        let before = (
            owner.submitted_frames(),
            owner.revision(),
            lab.counts(),
            lab.latest(),
        );
        let receipt = match lab.submit_frame(owner) {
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
                self.refused += 1;
                return;
            }
            Err(e) => panic!("actual combined owner failure {e:?}"),
        };
        assert_eq!(
            (receipt.frame(), receipt.revision()),
            (before.0 + 1, owner.revision())
        );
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
        self.first[receipt.revision() as usize].get_or_insert(receipt);
    }
}
pub(super) fn exercise(options: &Options) {
    with_combined(options,|lab|{
        let (mut owner,handle)=RuntimeOwner::new().unwrap();
        let mut proof=Proof::default();proof.step(lab,&mut owner);
        assert_eq!(proof.first[0].unwrap().route(),Route::Original);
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
        server.stop().unwrap();
        use std::io::Write;
        writeln!(std::io::stdout().lock(),"OWNED_IPC_AO_AUTO_OK rev={} submitted={} warm_original={} warm_ao={} shifted_hist={} adapted={} refused={} dispatches={} draws={} effects_applied=0",owner.revision(),owner.submitted_frames(),proof.warm[0],proof.warm[1],proof.shifted,proof.adapted,proof.refused,lab.counts().0,lab.counts().1).unwrap();
        Ok(())
    }).unwrap();
}
