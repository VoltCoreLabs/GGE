use gge_core::{execution_plan::*, frame_graph::*};
use std::panic::{AssertUnwindSafe, catch_unwind};

const HDR: Shape = Shape {
    width: 16,
    height: 8,
    samples: 1,
    format: Format::Rgba32Float,
    domain: Domain::SceneLinearRec709,
};
const EPOCH: GraphEpoch = GraphEpoch {
    device_owner: 3,
    device_generation: 4,
    resource_generation: 5,
};
const OFF: PlanId = PlanId(0);
const COLD: PlanId = PlanId(1);
const WARM: PlanId = PlanId(2);
const HISTORY: HistoryKey = HistoryKey(1);
const LINK: HistoryLink = HistoryLink {
    key: HISTORY,
    previous: ResourceId(5),
    next: ResourceId(6),
};

const fn r(id: u16, storage: Storage) -> Resource {
    Resource {
        id: ResourceId(id),
        shape: HDR,
        storage,
    }
}
const fn p(id: u16) -> Port {
    Port {
        id: ResourceId(id),
        expected: HDR,
    }
}
fn v(n: u8) -> Variant {
    Variant::new(n).unwrap()
}
const RESOURCES: [Resource; 8] = [
    r(0, Storage::Input { backing: 100 }),
    r(1, Storage::Transient),
    r(2, Storage::Transient),
    r(3, Storage::Transient),
    r(4, Storage::Retained),
    r(5, Storage::PreviousHistory { backing: 105 }),
    r(6, Storage::NextHistory),
    r(7, Storage::ExternalOutput { backing: 107 }),
];
const EXPORTS: [ResourceId; 3] = [ResourceId(4), ResourceId(6), ResourceId(7)];
static P0: [Port; 1] = [p(0)];
static P1: [Port; 1] = [p(1)];
static P2: [Port; 1] = [p(2)];
static P3: [Port; 1] = [p(3)];
static P35: [Port; 2] = [p(3), p(5)];
static P467: [Port; 3] = [p(4), p(6), p(7)];
fn test_passes() -> [Pass<'static>; 5] {
    // Deliberately unsorted declarations. Outputs A and C share a physical slot
    // only because their inclusive lifetimes do not overlap; B overlaps both.
    let run = Variants::only(v(1)).union(Variants::only(v(2)));
    [
        Pass {
            id: PassId(41),
            name: "warm resolve",
            reads: &P35,
            writes: &P467,
            after: &[],
            variants: Variants::only(v(2)),
        },
        Pass {
            id: PassId(30),
            name: "third",
            reads: &P2,
            writes: &P3,
            after: &[],
            variants: run,
        },
        Pass {
            id: PassId(10),
            name: "first",
            reads: &P0,
            writes: &P1,
            after: &[],
            variants: run,
        },
        Pass {
            id: PassId(40),
            name: "cold resolve",
            reads: &P3,
            writes: &P467,
            after: &[],
            variants: Variants::only(v(1)),
        },
        Pass {
            id: PassId(20),
            name: "second",
            reads: &P1,
            writes: &P2,
            after: &[],
            variants: run,
        },
    ]
}
fn plan_with(id: PlanId, link: HistoryLink) -> CheckedExecutionPlan {
    let passes = test_passes();
    let (mode, exports): (_, &[_]) = if id == OFF {
        (
            Mode::Bypass {
                original: ResourceId(0),
            },
            &[ResourceId(0)],
        )
    } else {
        (Mode::Execute, &EXPORTS)
    };
    let compiled = compile(&RESOURCES, &passes, exports, v(id.0)).unwrap();
    CheckedExecutionPlan::new(
        id,
        mode,
        PlanSpec {
            resources: &RESOURCES,
            passes: &passes,
            exports,
            history: &[link],
            variant: v(id.0),
        },
        &compiled,
    )
    .unwrap()
}
fn plans() -> Vec<CheckedExecutionPlan> {
    vec![
        plan_with(OFF, LINK),
        plan_with(COLD, LINK),
        plan_with(WARM, LINK),
    ]
}
fn session() -> ExecutionSession {
    ExecutionSession::new(EPOCH, plans()).unwrap()
}
fn backing(n: u64) -> BackingId {
    BackingId::new(n).unwrap()
}
fn rows(
    session: &ExecutionSession,
    id: PlanId,
    epoch: GraphEpoch,
    submission: u64,
    previous: u64,
    next: u64,
) -> Vec<FrameBinding> {
    session
        .plan(id)
        .unwrap()
        .resources()
        .iter()
        .map(|planned| {
            let r = planned.resource;
            let (declared_backing, native, content) = match r.storage {
                Storage::Input { backing } => (Some(backing), 2000, Content::Input { submission }),
                Storage::PreviousHistory { backing } => (
                    Some(backing),
                    previous,
                    Content::PreviousHistory {
                        submission: submission.saturating_sub(1),
                    },
                ),
                Storage::ExternalOutput { backing } => {
                    (Some(backing), 2002, Content::Uninitialized)
                }
                Storage::Transient => (
                    None,
                    1000 + u64::from(planned.transient_slot.unwrap()),
                    Content::Uninitialized,
                ),
                Storage::Retained => (None, 2001, Content::Uninitialized),
                Storage::NextHistory => (None, next, Content::Uninitialized),
            };
            FrameBinding {
                session: session.ticket(),
                id: r.id,
                shape: r.shape,
                epoch,
                declared_backing,
                backing: backing(native),
                content,
            }
        })
        .collect()
}
fn row(rows: &[FrameBinding], id: u16) -> FrameBinding {
    *rows.iter().find(|r| r.id == ResourceId(id)).unwrap()
}
fn row_mut(rows: &mut [FrameBinding], id: u16) -> &mut FrameBinding {
    rows.iter_mut().find(|r| r.id == ResourceId(id)).unwrap()
}
fn all_passes(mut frame: ExecutionFrame<'_>) -> FrameReceipt {
    while let Some(id) = frame.next_pass() {
        frame
            .run_pass(id, |ports| {
                assert_eq!(ports.id(), id);
                let ports: Vec<_> = ports.ports().collect();
                let actual: Vec<_> = ports.iter().map(|p| (p.binding.id.0, p.role)).collect();
                use PortRole::{Read, Write};
                let expected: &[(u16, PortRole)] = match id.0 {
                    10 => &[(0, Read), (1, Write)],
                    20 => &[(1, Read), (2, Write)],
                    30 => &[(2, Read), (3, Write)],
                    40 => &[(3, Read), (4, Write), (6, Write), (7, Write)],
                    41 => &[(3, Read), (5, Read), (4, Write), (6, Write), (7, Write)],
                    _ => panic!("unknown planned pass"),
                };
                assert_eq!(actual, expected);
                Ok::<_, ()>(())
            })
            .unwrap();
    }
    frame.finish().unwrap()
}

#[test]
fn all_ports_exact_scratch_history_retained_external_and_off_receipts() {
    let mut s = session();
    assert_eq!(
        s.plan(COLD)
            .unwrap()
            .passes()
            .iter()
            .map(|p| p.id().0)
            .collect::<Vec<_>>(),
        [10, 20, 30, 40]
    );
    assert_eq!(
        s.plan(WARM)
            .unwrap()
            .passes()
            .iter()
            .map(|p| p.id().0)
            .collect::<Vec<_>>(),
        [10, 20, 30, 41]
    );
    assert_eq!(s.plan(COLD).unwrap().scratch().slot_shapes(), [HDR, HDR]);
    let bindings = rows(&s, COLD, EPOCH, 10, 3100, 3000);
    assert_eq!(row(&bindings, 1).backing, row(&bindings, 3).backing);
    assert_ne!(row(&bindings, 1).backing, row(&bindings, 2).backing);
    assert!(s.history(HISTORY).is_none());
    let receipt = all_passes(s.begin_frame(COLD, EPOCH, 10, &bindings).unwrap());
    assert!(!receipt.bypass());
    assert_eq!(receipt.submission(), 10);
    assert_eq!(
        receipt
            .exports()
            .map(|e| (e.binding().id.0, e.origin()))
            .collect::<Vec<_>>(),
        [
            (4, ExportOrigin::DeclaredWrite),
            (6, ExportOrigin::DeclaredWrite),
            (7, ExportOrigin::DeclaredWrite)
        ]
    );
    assert_eq!(s.history(HISTORY).unwrap().backing(), backing(3000));
    assert_eq!(s.history(HISTORY).unwrap().submission(), 10);
    let warm = rows(&s, WARM, EPOCH, 11, 3000, 3001);
    let mut bad = warm.clone();
    row_mut(&mut bad, 5).backing = backing(3100);
    assert!(matches!(
        s.begin_frame(WARM, EPOCH, 11, &bad),
        Err(ExecutionError::HistoryMismatch(HISTORY))
    ));
    let mut bad = warm.clone();
    row_mut(&mut bad, 5).content = Content::PreviousHistory { submission: 9 };
    assert!(matches!(
        s.begin_frame(WARM, EPOCH, 11, &bad),
        Err(ExecutionError::HistoryMismatch(HISTORY))
    ));
    let mut bad = warm.clone();
    row_mut(&mut bad, 6).backing = backing(3000);
    assert!(matches!(
        s.begin_frame(WARM, EPOCH, 11, &bad),
        Err(ExecutionError::Aliased(..))
    ));
    // Admission refusals didn't consume submission or history.
    assert_eq!(s.history(HISTORY).unwrap().submission(), 10);
    all_passes(s.begin_frame(WARM, EPOCH, 11, &warm).unwrap());
    assert_eq!(s.history(HISTORY).unwrap().backing(), backing(3001));
    let off = rows(&s, OFF, EPOCH, 12, 0, 0);
    assert_eq!(off.len(), 1);
    let mut frame = s.begin_frame(OFF, EPOCH, 12, &off).unwrap();
    assert_eq!(frame.next_pass(), None);
    assert!(matches!(
        frame.run_pass(PassId(10), |_| -> Result<(), ()> {
            panic!("off dispatched")
        }),
        Err(RunError::Admission(ExecutionError::WrongPass {
            expected: None,
            actual: PassId(10)
        }))
    ));
    let receipt = frame.finish().unwrap();
    assert!(receipt.bypass());
    assert_eq!(
        receipt
            .exports()
            .map(|e| (e.binding(), e.submission(), e.origin()))
            .collect::<Vec<_>>(),
        [(off[0], 12, ExportOrigin::OriginalInput)]
    );
    assert!(s.history(HISTORY).is_none());
    let warm = rows(&s, WARM, EPOCH, 13, 3001, 3000);
    assert!(matches!(
        s.begin_frame(WARM, EPOCH, 13, &warm),
        Err(ExecutionError::HistoryUnavailable(HISTORY))
    ));
    let cold = rows(&s, COLD, EPOCH, 13, 0, 3000);
    all_passes(s.begin_frame(COLD, EPOCH, 13, &cold).unwrap());
    // A skipped submission cannot reuse a stale temporal sample, even with exact backing.
    let warm = rows(&s, WARM, EPOCH, 15, 3000, 3001);
    assert!(matches!(
        s.begin_frame(WARM, EPOCH, 15, &warm),
        Err(ExecutionError::HistoryMismatch(HISTORY))
    ));
    let cold = rows(&s, COLD, EPOCH, 15, 0, 3001);
    all_passes(s.begin_frame(COLD, EPOCH, 15, &cold).unwrap());
    s.invalidate_history().unwrap();
    let warm = rows(&s, WARM, EPOCH, 16, 3001, 3000);
    assert!(matches!(
        s.begin_frame(WARM, EPOCH, 16, &warm),
        Err(ExecutionError::HistoryUnavailable(HISTORY))
    ));
}

#[test]
fn admission_exact_order_shape_epoch_content_declared_key_and_native_alias() {
    let mut s = session();
    let good = rows(&s, COLD, EPOCH, 0, 0, 3000);
    assert!(matches!(
        s.begin_frame(COLD, EPOCH, 0, &good[..good.len() - 1]),
        Err(ExecutionError::BindingCount)
    ));
    let mut extra = good.clone();
    extra.push(good[0]);
    assert!(matches!(
        s.begin_frame(COLD, EPOCH, 0, &extra),
        Err(ExecutionError::BindingCount)
    ));
    let mut bad = good.clone();
    bad.swap(0, 1);
    assert!(matches!(
        s.begin_frame(COLD, EPOCH, 0, &bad),
        Err(ExecutionError::BindingMismatch(..))
    ));
    let mut bad = good.clone();
    row_mut(&mut bad, 0).shape.width += 1;
    assert!(matches!(
        s.begin_frame(COLD, EPOCH, 0, &bad),
        Err(ExecutionError::BindingMismatch(ResourceId(0)))
    ));
    let mut bad = good.clone();
    row_mut(&mut bad, 7).declared_backing = Some(999);
    assert!(matches!(
        s.begin_frame(COLD, EPOCH, 0, &bad),
        Err(ExecutionError::BindingMismatch(ResourceId(7)))
    ));
    let mut bad = good.clone();
    row_mut(&mut bad, 0).content = Content::Input { submission: 5 };
    assert!(matches!(
        s.begin_frame(COLD, EPOCH, 0, &bad),
        Err(ExecutionError::BindingMismatch(ResourceId(0)))
    ));
    let mut bad = good.clone();
    row_mut(&mut bad, 4).content = Content::Input { submission: 0 };
    assert!(matches!(
        s.begin_frame(COLD, EPOCH, 0, &bad),
        Err(ExecutionError::BindingMismatch(ResourceId(4)))
    ));
    let mut bad = good.clone();
    row_mut(&mut bad, 6).epoch.resource_generation -= 1;
    assert!(matches!(
        s.begin_frame(COLD, EPOCH, 0, &bad),
        Err(ExecutionError::BindingMismatch(ResourceId(6)))
    ));
    let mut bad = good.clone();
    row_mut(&mut bad, 3).backing = backing(3999);
    assert!(matches!(
        s.begin_frame(COLD, EPOCH, 0, &bad),
        Err(ExecutionError::ScratchIdentity(..))
    ));
    for (first, second) in [(1, 2), (0, 7), (0, 4), (4, 6), (7, 6), (1, 4)] {
        let mut bad = good.clone();
        row_mut(&mut bad, second).backing = row(&good, first).backing;
        assert!(
            matches!(
                s.begin_frame(COLD, EPOCH, 0, &bad),
                Err(ExecutionError::Aliased(..))
            ),
            "alias {first}/{second}"
        );
    }
    assert!(matches!(
        s.begin_frame(PlanId(31), EPOCH, 0, &good),
        Err(ExecutionError::UnknownPlan(PlanId(31)))
    ));
    assert!(matches!(
        s.begin_frame(
            COLD,
            GraphEpoch {
                device_owner: 9,
                ..EPOCH
            },
            0,
            &good
        ),
        Err(ExecutionError::ForeignEpoch)
    ));
    assert!(BackingId::new(0).is_none());
    let mut f = s.begin_frame(COLD, EPOCH, 0, &good).unwrap();
    assert!(matches!(
        f.run_pass(PassId(20), |_| -> Result<(), ()> {
            panic!("bad order invoked")
        }),
        Err(RunError::Admission(ExecutionError::WrongPass {
            expected: Some(PassId(10)),
            actual: PassId(20)
        }))
    ));
    all_passes(f);
    assert!(matches!(
        s.begin_frame(COLD, EPOCH, 0, &good),
        Err(ExecutionError::NonMonotonicSubmission)
    ));
}

#[test]
fn failed_unwound_incomplete_and_forgotten_frame_never_commit_history() {
    let mut s = session();
    let b = rows(&s, COLD, EPOCH, 0, 0, 3000);
    let mut f = s.begin_frame(COLD, EPOCH, 0, &b).unwrap();
    assert_eq!(
        f.run_pass(PassId(10), |_| Err::<(), _>(42)),
        Err(RunError::Work(42))
    );
    assert!(matches!(
        f.run_pass(PassId(10), |_| -> Result<(), ()> {
            panic!("poison invoked")
        }),
        Err(RunError::Admission(ExecutionError::FrameFailed))
    ));
    assert!(matches!(f.finish(), Err(ExecutionError::FrameFailed)));
    assert!(s.history(HISTORY).is_none());
    assert!(matches!(
        s.begin_frame(COLD, EPOCH, 1, &b),
        Err(ExecutionError::Poisoned)
    ));
    let mut s = session();
    let b = rows(&s, COLD, EPOCH, 0, 0, 3000);
    let mut f = s.begin_frame(COLD, EPOCH, 0, &b).unwrap();
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        let _ = f.run_pass(PassId(10), |_| -> Result<(), ()> {
            panic!("intentional pass unwind")
        });
    }));
    assert!(unwound.is_err());
    assert!(matches!(f.finish(), Err(ExecutionError::FrameFailed)));
    assert!(matches!(
        s.invalidate_history(),
        Err(ExecutionError::Poisoned)
    ));
    let mut s = session();
    let b = rows(&s, COLD, EPOCH, 0, 0, 3000);
    assert!(matches!(
        s.begin_frame(COLD, EPOCH, 0, &b).unwrap().finish(),
        Err(ExecutionError::Incomplete)
    ));
    assert!(matches!(
        s.begin_frame(COLD, EPOCH, 1, &b),
        Err(ExecutionError::Poisoned)
    ));
    let mut s = session();
    let b = rows(&s, COLD, EPOCH, 0, 0, 3000);
    drop(s.begin_frame(COLD, EPOCH, 0, &b).unwrap());
    assert!(matches!(
        s.begin_frame(COLD, EPOCH, 1, &b),
        Err(ExecutionError::Poisoned)
    ));
    let mut s = session();
    let b = rows(&s, COLD, EPOCH, 0, 0, 3000);
    let mut f = s.begin_frame(COLD, EPOCH, 0, &b).unwrap();
    while let Some(id) = f.next_pass() {
        f.run_pass(id, |_| Ok::<_, ()>(())).unwrap();
    }
    std::mem::forget(f);
    assert!(matches!(
        s.begin_frame(COLD, EPOCH, 1, &b),
        Err(ExecutionError::UnfinishedFrame)
    ));
    assert!(s.history(HISTORY).is_none());
    assert!(matches!(
        s.invalidate_history(),
        Err(ExecutionError::UnfinishedFrame)
    ));
    // Explicit new resource generation does not admit old bindings or history.
    let epoch = GraphEpoch {
        resource_generation: 6,
        ..EPOCH
    };
    let mut equivalent_epoch = session();
    assert_ne!(equivalent_epoch.ticket(), b[0].session);
    assert!(matches!(
        equivalent_epoch.begin_frame(COLD, EPOCH, 0, &b),
        Err(ExecutionError::BindingMismatch(..))
    ));
    assert_eq!(equivalent_epoch.ticket().epoch(), EPOCH);
    let mut fresh = ExecutionSession::new(epoch, plans()).unwrap();
    assert!(matches!(
        fresh.begin_frame(COLD, epoch, 0, &b),
        Err(ExecutionError::BindingMismatch(..))
    ));
    let warm = rows(&fresh, WARM, epoch, 0, 3000, 3001);
    assert!(matches!(
        fresh.begin_frame(WARM, epoch, 0, &warm),
        Err(ExecutionError::HistoryUnavailable(HISTORY))
    ));
    let cold = rows(&fresh, COLD, epoch, 0, 0, 3000);
    all_passes(fresh.begin_frame(COLD, epoch, 0, &cold).unwrap());
}

#[test]
fn setup_recompiles_and_rejects_bad_modes_history_schema_and_forged_slots() {
    let passes = test_passes();
    let good = compile(&RESOURCES, &passes, &EXPORTS, v(1)).unwrap();
    let build = |compiled: &Compiled, links: &[HistoryLink], mode| {
        CheckedExecutionPlan::new(
            COLD,
            mode,
            PlanSpec {
                resources: &RESOURCES,
                passes: &passes,
                exports: &EXPORTS,
                history: links,
                variant: v(1),
            },
            compiled,
        )
    };
    let mut forged = good.clone();
    forged.order.swap(0, 1);
    assert!(matches!(
        build(&forged, &[LINK], Mode::Execute),
        Err(ExecutionPlanError::Scratch(..))
    ));
    let mut forged = good.clone();
    forged.lifetimes[0].last = usize::MAX;
    assert!(matches!(
        build(&forged, &[LINK], Mode::Execute),
        Err(ExecutionPlanError::Scratch(..))
    ));
    let mut forged = good.clone();
    forged.transient_slot_count = usize::MAX;
    assert!(matches!(
        build(&forged, &[LINK], Mode::Execute),
        Err(ExecutionPlanError::Scratch(..))
    ));
    assert!(matches!(
        build(&good, &[], Mode::Execute),
        Err(ExecutionPlanError::UnpairedHistory(..))
    ));
    assert!(matches!(
        build(&good, &[LINK, LINK], Mode::Execute),
        Err(ExecutionPlanError::InvalidHistory(HISTORY))
    ));
    assert!(matches!(
        build(
            &good,
            &[HistoryLink {
                next: ResourceId(4),
                ..LINK
            }],
            Mode::Execute
        ),
        Err(ExecutionPlanError::InvalidHistory(HISTORY))
    ));
    assert!(matches!(
        build(
            &good,
            &[LINK],
            Mode::Bypass {
                original: ResourceId(0)
            }
        ),
        Err(ExecutionPlanError::InvalidMode)
    ));
    let off = compile(&RESOURCES, &passes, &[ResourceId(0)], v(0)).unwrap();
    assert!(matches!(
        CheckedExecutionPlan::new(
            OFF,
            Mode::Execute,
            PlanSpec {
                resources: &RESOURCES,
                passes: &passes,
                exports: &[ResourceId(0)],
                history: &[LINK],
                variant: v(0)
            },
            &off
        ),
        Err(ExecutionPlanError::InvalidMode)
    ));
    let scratch_export = compile(&RESOURCES, &passes, &[ResourceId(1)], v(1)).unwrap();
    assert!(matches!(
        CheckedExecutionPlan::new(
            COLD,
            Mode::Execute,
            PlanSpec {
                resources: &RESOURCES,
                passes: &passes,
                exports: &[ResourceId(1)],
                history: &[LINK],
                variant: v(1)
            },
            &scratch_export
        ),
        Err(ExecutionPlanError::Scratch(..))
    ));
    let read_only = [Pass {
        id: PassId(2),
        name: "history without replacement",
        reads: &[p(5)],
        writes: &[p(7)],
        after: &[],
        variants: Variants::ALL,
    }];
    let read_only_compiled = compile(&RESOURCES, &read_only, &[ResourceId(7)], v(0)).unwrap();
    assert!(matches!(
        CheckedExecutionPlan::new(
            COLD,
            Mode::Execute,
            PlanSpec {
                resources: &RESOURCES,
                passes: &read_only,
                exports: &[ResourceId(7)],
                history: &[LINK],
                variant: v(0)
            },
            &read_only_compiled
        ),
        Err(ExecutionPlanError::WarmWithoutNext(HISTORY))
    ));
    assert!(matches!(
        ExecutionSession::new(EPOCH, vec![plan_with(OFF, LINK), plan_with(OFF, LINK)]),
        Err(ExecutionError::DuplicatePlan(OFF))
    ));
    assert!(matches!(
        ExecutionSession::new(
            EPOCH,
            vec![
                plan_with(OFF, LINK),
                plan_with(
                    COLD,
                    HistoryLink {
                        key: HistoryKey(2),
                        ..LINK
                    }
                )
            ]
        ),
        Err(ExecutionError::HistorySchemaMismatch)
    ));
    assert!(matches!(
        ExecutionSession::new(
            GraphEpoch {
                device_owner: 0,
                ..EPOCH
            },
            plans()
        ),
        Err(ExecutionError::InvalidEpoch)
    ));
}

#[test]
fn established_history_is_inaccessible_after_partial_warm_failure_drop_or_forget() {
    for case in 0..4 {
        let mut s = session();
        let cold = rows(&s, COLD, EPOCH, 0, 0, 3000);
        all_passes(s.begin_frame(COLD, EPOCH, 0, &cold).unwrap());
        let prior = s.history(HISTORY).unwrap();
        assert_eq!((prior.submission(), prior.backing()), (0, backing(3000)));
        let warm = rows(&s, WARM, EPOCH, 1, 3000, 3001);
        let mut frame = s.begin_frame(WARM, EPOCH, 1, &warm).unwrap();
        match case {
            0 => {
                // Drop before the first pass, even though prior history was valid.
                drop(frame);
            }
            1 => {
                frame.run_pass(PassId(10), |_| Ok::<_, ()>(())).unwrap();
                assert_eq!(
                    frame.run_pass(PassId(20), |_| Err::<(), _>(42)),
                    Err(RunError::Work(42))
                );
                assert!(matches!(frame.finish(), Err(ExecutionError::FrameFailed)));
            }
            2 => {
                frame.run_pass(PassId(10), |_| Ok::<_, ()>(())).unwrap();
                std::mem::forget(frame);
            }
            3 => {
                while let Some(id) = frame.next_pass() {
                    frame.run_pass(id, |_| Ok::<_, ()>(())).unwrap();
                }
                // All writes were attested, but without finish no next history is valid.
                std::mem::forget(frame);
            }
            _ => unreachable!(),
        }
        assert!(
            s.history(HISTORY).is_none(),
            "failed/incomplete frame exposed prior or new history"
        );
        let next = rows(&s, COLD, EPOCH, 2, 0, 3002);
        assert!(matches!(
            s.begin_frame(COLD, EPOCH, 2, &next),
            Err(ExecutionError::Poisoned | ExecutionError::UnfinishedFrame)
        ));
    }
}
