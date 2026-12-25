//! Independent native test-only owned graph consumer/marker witness. Never
//! inference from CPU timings, game identity, effect availability or FPS.
use gge_core::execution_plan::{GraphEpoch, PlanId};
use gge_gfx_d3d11::{
    graph_executor::{
        GraphError, GraphExecutor, GraphProfiler, NativeBinding, NativeFrameReceipt, ProfileError,
        ProfileSubmission, ProfiledFrame,
    },
    resources::OwnedResources,
};
use gge_profiler::frame_query::{
    Aggregate, FrameStatus, PassKey, PassTiming, Reject,
    d3d11::{Admission, FramePoll},
};
use std::{
    io::Write,
    time::{Duration, Instant},
};
use windows::Win32::Graphics::Direct3D11::*;
mod consumer;
use consumer::consumer;

pub(super) struct Witness<'ctx> {
    ring: GraphProfiler<'ctx>,
    keys: Vec<PassKey>,
    valid: usize,
    off: usize,
}
impl<'ctx> Witness<'ctx> {
    pub(super) unsafe fn new(
        graph: &GraphExecutor<'ctx>,
        plans: &[PlanId],
        keys: &[(u8, u8)],
    ) -> Self {
        let keys: Vec<_> = keys
            .iter()
            .map(|&(effect, ordinal)| PassKey::new(effect, ordinal).unwrap())
            .collect();
        let ring = unsafe { graph.create_profiler(plans, 1) }.unwrap();
        assert_eq!(ring.plan().keys().collect::<Vec<_>>(), keys);
        Self {
            ring,
            keys,
            valid: 0,
            off: 0,
        }
    }
    #[allow(
        clippy::too_many_arguments,
        reason = "explicit actual checked native preadmission witness"
    )]
    pub(super) unsafe fn refuse(
        &mut self,
        graph: &mut GraphExecutor<'ctx>,
        id: PlanId,
        epoch: GraphEpoch,
        submission: u64,
        arena: Option<&OwnedResources>,
        resources: &[NativeBinding<'_>],
        expected: GraphError,
    ) {
        assert_eq!(self.ring.pending_count(), 0);
        assert!(
            matches!(unsafe{graph.execute_profiled_frame(id,epoch,submission,arena,resources,&mut self.ring)},Err(ProfileError::Graph{error,timing:None}) if error==expected)
        );
        assert_eq!(self.ring.poll_oldest(), FramePoll::Empty);
    }
    pub(super) fn pending(&self) -> usize {
        self.ring.pending_count()
    }
    pub(super) fn finish(&mut self) {
        assert!(
            self.valid > 0,
            "actual WARP must produce at least one calibrated complete bracket"
        );
        assert!(self.off > 0);
        assert_eq!(self.ring.poll_oldest(), FramePoll::Empty);
    }
    fn collect(&mut self, submission: ProfileSubmission) {
        assert_eq!(submission.owner(), self.ring.owner());
        if submission.admission() == Admission::NoDispatch {
            assert_eq!(submission.status(), FrameStatus::NoDispatch);
            assert_eq!(self.ring.poll_oldest(), FramePoll::Empty);
            self.off += 1;
            return;
        }
        assert_eq!(submission.admission(), Admission::Recorded);
        assert_eq!(submission.status(), FrameStatus::Complete);
        let deadline = Instant::now() + Duration::from_secs(10);
        let r = loop {
            match self.ring.poll_oldest() {
                FramePoll::Completed(r) => break r,
                FramePoll::Pending { frame } => {
                    assert_eq!(frame, submission.frame());
                    assert!(Instant::now() < deadline);
                    std::thread::sleep(Duration::from_millis(1));
                }
                other => panic!("unexpected actual graph timing poll {other:?}"),
            }
        };
        assert_eq!(
            (r.owner(), r.frame()),
            (submission.owner(), submission.frame())
        );
        assert!(r.passes().map(|row| row.key).eq(self.keys.iter().copied()));
        match r.aggregate() {
            Aggregate::Interval(a) => {
                let check = |m: gge_profiler::Sample| {
                    assert_eq!(
                        (m.frame, m.frequency_hz),
                        (submission.frame().get(), a.frequency_hz)
                    );
                    assert!(m.frequency_hz > 0 && m.start_tick <= m.end_tick);
                    assert_eq!(
                        m.elapsed_ns(),
                        Some(
                            u128::from(m.end_tick - m.start_tick) * 1_000_000_000
                                / u128::from(m.frequency_hz)
                        )
                    );
                };
                check(a);
                let mut last = a.start_tick;
                let mut stdout = std::io::stdout().lock();
                writeln!(stdout,"OWNED_GRAPH_PROFILE WARP frame={} aggregate_start={} aggregate_end={} hz={} status=actual_consumer_submitted_no_present",a.frame,a.start_tick,a.end_tick,a.frequency_hz).unwrap();
                for row in r.passes() {
                    let PassTiming::Interval(m) = row.timing else {
                        panic!("partial numeric interval")
                    };
                    check(m);
                    assert!(last <= m.start_tick && m.end_tick <= a.end_tick);
                    last = m.end_tick;
                    writeln!(stdout,"OWNED_GRAPH_PROFILE WARP frame={} effect={} ordinal={} start={} end={} hz={}",m.frame,row.key.effect(),row.key.ordinal(),m.start_tick,m.end_tick,m.frequency_hz).unwrap();
                }
                stdout.flush().unwrap();
                self.valid += 1;
            }
            Aggregate::Discarded(reason) => {
                assert!(matches!(
                    reason,
                    Reject::ClockDisjoint
                        | Reject::ZeroFrequency
                        | Reject::ReversedAggregate
                        | Reject::MissingOrUnexpectedMarker
                        | Reject::MarkerOrderOrContainment
                ));
                assert!(
                    r.passes()
                        .all(|row| row.timing == PassTiming::Discarded(reason))
                );
                let mut stdout = std::io::stdout().lock();
                writeln!(
                    stdout,
                    "OWNED_GRAPH_PROFILE WARP frame={} status=discarded reason={reason:?}",
                    submission.frame()
                )
                .unwrap();
                stdout.flush().unwrap();
            }
        }
        assert_eq!(self.ring.pending_count(), 0);
    }
}
/// Keep plain and profiled receipts tied to their original native graph loan.
pub(super) enum Receipt<'frame> {
    Plain(NativeFrameReceipt<'frame>),
    Profiled(ProfiledFrame<'frame>),
}
impl Receipt<'_> {
    pub(super) fn native(&self) -> &NativeFrameReceipt<'_> {
        match self {
            Self::Plain(r) => r,
            Self::Profiled(r) => r.native(),
        }
    }
}
#[allow(
    clippy::too_many_arguments,
    reason = "explicit independent native test owner and exact graph admission"
)]
pub(super) unsafe fn execute<'frame, 'ctx>(
    graph: &'frame mut GraphExecutor<'ctx>,
    id: PlanId,
    epoch: GraphEpoch,
    submission: u64,
    arena: Option<&'frame OwnedResources>,
    resources: &'frame [NativeBinding<'frame>],
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    profile: Option<&mut Witness<'ctx>>,
) -> Receipt<'frame> {
    if let Some(p) = profile {
        let result = unsafe {
            graph.execute_profiled_frame(id, epoch, submission, arena, resources, &mut p.ring)
        }
        .unwrap();
        consumer(d, c, result.native());
        p.collect(result.timing());
        Receipt::Profiled(result)
    } else {
        Receipt::Plain(
            unsafe { graph.execute_frame(id, epoch, submission, arena, resources) }.unwrap(),
        )
    }
}
