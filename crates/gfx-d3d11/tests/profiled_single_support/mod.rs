//! Shared test-only independent consumer/timestamp witness for the two exact
//! closed single-pass checked graph effects G07 and G11; no new native API.
use gge_core::execution_plan::{ExportOrigin, GraphEpoch, PlanId};
use gge_gfx_d3d11::graph_executor::{GraphProfiler, ProfileSubmission, ProfiledFrame};
use gge_profiler::{
    Sample,
    frame_query::{
        Aggregate, FrameStatus, PassKey, PassTiming,
        d3d11::{Admission, FramePoll},
    },
};
use std::{
    io::Write,
    num::NonZeroU64,
    time::{Duration, Instant},
};
use windows::{
    Win32::Graphics::{
        Direct3D11::*,
        Dxgi::Common::{DXGI_FORMAT_R32G32B32A32_FLOAT, DXGI_SAMPLE_DESC},
    },
    core::{IUnknown, Interface},
};
fn id<T: Interface>(v: &T) -> usize {
    v.cast::<IUnknown>().unwrap().as_raw() as usize
}
fn describe(t: &ID3D11Texture2D) -> D3D11_TEXTURE2D_DESC {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { t.GetDesc(&mut desc) };
    desc
}
pub(super) fn consumer(device: &ID3D11Device, extent: [u32; 2]) -> ID3D11Texture2D {
    let mut t = None;
    unsafe {
        device
            .CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: extent[0],
                    Height: extent[1],
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    ..Default::default()
                },
                None,
                Some(&mut t),
            )
            .unwrap();
    }
    t.unwrap()
}
/// Immutable, test-owner-only acknowledgement after the actual independent
/// native CopyResource/Flush/device-health boundary. Graph receipt/query alone
/// is not enough. This is not GPU completion, Present or real effect applied.
#[derive(Clone, Copy, Debug)]
pub(super) struct Accepted {
    timing: ProfileSubmission,
}
impl Accepted {
    pub(super) fn admission(self) -> Admission {
        self.timing.admission()
    }
}
pub(super) struct Expected<'a> {
    pub epoch: GraphEpoch,
    pub plan: PlanId,
    pub submission: u64,
    pub texture: &'a ID3D11Texture2D,
    pub bypass: bool,
}
pub(super) fn copy_boundary(
    ctx: &ID3D11DeviceContext,
    profiler: &GraphProfiler<'_>,
    frame: &ProfiledFrame<'_>,
    expected: Expected<'_>,
    output: &ID3D11Texture2D,
) -> Accepted {
    let Expected {
        epoch,
        plan,
        submission,
        texture,
        bypass,
    } = expected;
    let native = frame.native();
    let timing = frame.timing();
    assert_eq!(
        (
            native.logical().epoch(),
            native.logical().plan(),
            native.logical().submission(),
            native.logical().bypass()
        ),
        (epoch, plan, submission, bypass)
    );
    assert_eq!(
        (timing.owner(), timing.frame()),
        (profiler.owner(), NonZeroU64::new(submission).unwrap())
    );
    assert_eq!(native.exports().len(), 1);
    let export = native.exports().next().unwrap();
    assert_eq!(export.receipt().submission(), submission);
    assert_eq!(
        export.receipt().origin(),
        if bypass {
            ExportOrigin::OriginalInput
        } else {
            ExportOrigin::DeclaredWrite
        }
    );
    assert_eq!(id(export.texture()), id(texture));
    assert_ne!(id(export.texture()), id(output));
    let d = unsafe { ctx.GetDevice() }.unwrap();
    for t in [export.texture(), output] {
        assert_eq!(id(&unsafe { t.GetDevice() }.unwrap()), id(&d));
    }
    let a = describe(export.texture());
    let b = describe(output);
    assert_eq!(
        (
            a.Width,
            a.Height,
            a.Format,
            a.MipLevels,
            a.ArraySize,
            a.SampleDesc
        ),
        (
            b.Width,
            b.Height,
            b.Format,
            b.MipLevels,
            b.ArraySize,
            b.SampleDesc
        )
    );
    assert_eq!(
        (a.Format, a.SampleDesc.Count, a.SampleDesc.Quality),
        (DXGI_FORMAT_R32G32B32A32_FLOAT, 1, 0)
    );
    assert_eq!(
        timing.status(),
        if bypass {
            FrameStatus::NoDispatch
        } else {
            FrameStatus::Complete
        }
    );
    // The marker bracket and all per-pass native leases ended before any of
    // this actual consumer work. Fixture readback is also outside the bracket.
    unsafe {
        ctx.CopyResource(output, export.texture());
        ctx.Flush();
        d.GetDeviceRemovedReason().unwrap();
    }
    Accepted { timing }
}
fn calibrate(s: Sample) -> u128 {
    assert!(s.frequency_hz != 0 && s.end_tick >= s.start_tick);
    let ns = u128::from(s.end_tick - s.start_tick) * 1_000_000_000 / u128::from(s.frequency_hz);
    assert_eq!(s.elapsed_ns(), Some(ns));
    ns
}
pub(super) fn expect_lane(profiler: &GraphProfiler<'_>, effect: u8) {
    assert!(matches!(effect, 7 | 11));
    assert!(
        profiler
            .plan()
            .keys()
            .eq([PassKey::new(effect, 0).unwrap()])
    );
}
pub(super) fn drain_recorded(
    profiler: &mut GraphProfiler<'_>,
    accepted: Accepted,
    full: Accepted,
    off: Accepted,
    effect: u8,
) {
    assert!(matches!(effect, 7 | 11));
    assert_eq!(accepted.timing.admission(), Admission::Recorded);
    assert_eq!(accepted.timing.owner(), profiler.owner());
    assert_eq!(full.timing.owner(), accepted.timing.owner());
    assert_eq!(off.timing.owner(), accepted.timing.owner());
    assert_eq!(full.timing.frame().get(), accepted.timing.frame().get() + 1);
    assert_eq!(off.timing.frame().get(), full.timing.frame().get() + 1);
    assert_eq!(
        (full.timing.admission(), off.timing.admission()),
        (Admission::Full, Admission::NoDispatch)
    );
    let deadline = Instant::now() + Duration::from_secs(8);
    let receipt = loop {
        assert!(
            Instant::now() < deadline,
            "bounded oldest native DONOTFLUSH poll"
        );
        match profiler.poll_oldest() {
            FramePoll::Completed(v) => break v,
            FramePoll::Pending { frame } => {
                assert_eq!(frame, accepted.timing.frame());
                std::thread::sleep(Duration::from_millis(1));
            }
            other => panic!("actual native single-lane timing unavailable {other:?}"),
        }
    };
    assert_eq!(
        (receipt.owner(), receipt.frame()),
        (accepted.timing.owner(), accepted.timing.frame())
    );
    let Aggregate::Interval(a) = receipt.aggregate() else {
        panic!("actual aggregate invalid {:?}", receipt.aggregate());
    };
    assert_eq!(a.frame, receipt.frame().get());
    let ns = calibrate(a);
    assert!(ns > 0);
    let passes = receipt.passes();
    assert_eq!(passes.len(), 1);
    let pass = passes.into_iter().next().unwrap();
    assert_eq!(pass.key, PassKey::new(effect, 0).unwrap());
    let PassTiming::Interval(p) = pass.timing else {
        panic!("actual marker {:?}", pass.timing);
    };
    assert_eq!((p.frame, p.frequency_hz), (a.frame, a.frequency_hz));
    assert!(p.start_tick >= a.start_tick && p.end_tick <= a.end_tick);
    assert!(calibrate(p) <= ns);
    assert_eq!(profiler.pending_count(), 0);
    assert_eq!(profiler.poll_oldest(), FramePoll::Empty);
    // Direct test stdout, bounded independently valid raw calibrated native data.
    let mut out = std::io::stdout().lock();
    writeln!(out,"OWNED_PROFILED_G{effect:02} frame={} effect_ordinal=0 aggregate_start={} aggregate_end={} marker_start={} marker_end={} frequency_hz={} aggregate_ns={} marker_ns={} owner_consumer=true scope=owned_WARP_no_game full_frame={} full_timing=ring_full off_frame={} off_timing=no_dispatch",a.frame,a.start_tick,a.end_tick,p.start_tick,p.end_tick,a.frequency_hz,ns,calibrate(p),full.timing.frame(),off.timing.frame()).unwrap();
    out.flush().unwrap();
}
