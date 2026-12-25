use super::*;

fn n(v: u64) -> NonZeroU64 {
    NonZeroU64::new(v).unwrap()
}
fn settings(mode: Mode) -> Settings {
    Settings {
        enabled: true,
        mode,
        requested_tier: Tier::Ultra,
        target_gpu_ns: n(1_000_000),
        max_owned_logical_bytes: n(1_000),
    }
}
fn state(tier: Tier) -> StateKey {
    StateKey {
        device_epoch: n(1),
        graph_generation: n(1),
        config_revision: 0,
        quality_revision: 0,
        adapter: Adapter::Hardware,
        active_tier: tier,
    }
}
fn roomy() -> MemoryEvidence {
    MemoryEvidence {
        owned_logical_bytes: Some(100),
        process: Some(ProcessVideoMemory {
            usage_bytes: 200,
            budget_bytes: n(1_000),
        }),
    }
}
fn measure(ns: u64) -> GpuEvidence {
    GpuEvidence::Interval {
        start_tick: 10,
        end_tick: 10 + ns,
        frequency_hz: 1_000_000_000,
    }
}
fn obs(
    c: &mut Controller,
    frame: u64,
    gpu: GpuEvidence,
    memory: MemoryEvidence,
) -> ObservedDecision {
    c.observe(Observation {
        state: c.active(),
        frame: n(frame),
        gpu,
        memory,
    })
    .unwrap()
}
fn high(c: &mut Controller, f: u64) -> ObservedDecision {
    obs(c, f, measure(1_100_001), roomy())
}
fn low(c: &mut Controller, f: u64) -> ObservedDecision {
    obs(c, f, measure(749_999), roomy())
}
fn proposal(d: ObservedDecision) -> Proposal {
    let Decision::Propose(p) = d.decision else {
        panic!("expected proposal: {d:?}")
    };
    p
}
fn down(c: &mut Controller, first: u64) -> Proposal {
    assert_eq!(high(c, first).decision, Decision::Hold(Hold::Counting));
    assert_eq!(high(c, first + 1).decision, Decision::Hold(Hold::Counting));
    proposal(high(c, first + 2))
}
fn actual_change(p: Proposal) -> StateKey {
    StateKey {
        active_tier: p.target(),
        quality_revision: p.prior().quality_revision + 1,
        graph_generation: n(p.prior().graph_generation.get() + 1),
        ..p.prior()
    }
}

#[test]
fn exact_whole_scope_integer_timing_distinguishes_invalid_unavailable_and_zero() {
    for (gpu, expected) in [
        (
            GpuEvidence::Interval {
                start_tick: 2,
                end_tick: 3,
                frequency_hz: 3,
            },
            Timing::ReportedNs(333_333_333),
        ),
        (
            GpuEvidence::Interval {
                start_tick: u64::MAX,
                end_tick: u64::MAX,
                frequency_hz: 1,
            },
            Timing::ReportedNs(0),
        ),
        (
            GpuEvidence::Interval {
                start_tick: 0,
                end_tick: u64::MAX,
                frequency_hz: 1,
            },
            Timing::ReportedNs(u128::from(u64::MAX) * 1_000_000_000),
        ),
        (
            GpuEvidence::Interval {
                start_tick: 1,
                end_tick: 2,
                frequency_hz: 0,
            },
            Timing::Invalid(InvalidTiming::ZeroFrequency),
        ),
        (
            GpuEvidence::Interval {
                start_tick: 2,
                end_tick: 1,
                frequency_hz: 1,
            },
            Timing::Invalid(InvalidTiming::ReversedTicks),
        ),
    ] {
        assert_eq!(gpu.classify(), expected);
    }
    for reason in [
        Unavailable::NotMeasured,
        Unavailable::Pending,
        Unavailable::ClockDisjoint,
        Unavailable::NativeQueryFailure,
        Unavailable::RingFull,
        Unavailable::Abandoned,
        Unavailable::PassFailed,
        Unavailable::PassUnwound,
        Unavailable::IncompleteScope,
        Unavailable::NoDispatch,
    ] {
        assert_eq!(
            GpuEvidence::Unavailable(reason).classify(),
            Timing::Unavailable(reason)
        );
    }
}
#[test]
fn settings_manual_and_disabled_never_silently_change_even_under_mem_pressure() {
    let mut invalid = settings(Mode::Manual);
    invalid.target_gpu_ns = n(MAX_TARGET_NS + 1);
    assert!(matches!(
        Controller::new(invalid, state(Tier::Ultra), None),
        Err(Error::InvalidSettings)
    ));
    assert!(matches!(
        Controller::new(settings(Mode::Manual), state(Tier::Quality), None),
        Err(Error::InvalidActiveTier)
    ));
    let pressure = MemoryEvidence {
        owned_logical_bytes: Some(1_001),
        process: Some(ProcessVideoMemory {
            usage_bytes: 2_000,
            budget_bytes: n(1_000),
        }),
    };
    for (cfg, key, reason) in [
        (settings(Mode::Manual), state(Tier::Ultra), Hold::Manual),
        (
            Settings {
                enabled: false,
                ..settings(Mode::Adaptive)
            },
            state(Tier::Balanced),
            Hold::Disabled,
        ),
        (
            settings(Mode::Adaptive),
            StateKey {
                adapter: Adapter::Warp,
                ..state(Tier::Balanced)
            },
            Hold::SoftwareAdapter,
        ),
    ] {
        let mut c = Controller::new(cfg, key, None).unwrap();
        for f in 1..=200 {
            let got = obs(
                &mut c,
                f,
                measure(if f % 2 == 0 { 0 } else { 2_000_000 }),
                pressure,
            );
            assert_eq!(got.decision, Decision::Hold(reason));
            assert_eq!(got.memory.owned_over_limit, Some(true));
        }
        assert_eq!(c.active(), key);
        assert_eq!(c.settings(), cfg);
        assert!(c.pending().is_none());
    }
}
#[test]
fn down_threshold_gap_unknown_replay_pending_and_exact_owner_ack() {
    let key = state(Tier::Quality);
    let mut c = Controller::new(settings(Mode::Adaptive), key, None).unwrap();
    assert_eq!(
        obs(&mut c, 1, measure(1_100_000), roomy()).decision,
        Decision::Hold(Hold::InBand)
    );
    assert_eq!(high(&mut c, 2).over_frames, 1);
    assert_eq!(
        obs(
            &mut c,
            3,
            GpuEvidence::Unavailable(Unavailable::Pending),
            roomy()
        )
        .decision,
        Decision::Hold(Hold::WaitingForTiming)
    );
    assert_eq!(c.last_frame(), Some(n(2)));
    assert_eq!(high(&mut c, 3).over_frames, 2);
    assert_eq!(high(&mut c, 5).over_frames, 1); // gap interrupts streak
    assert_eq!(
        obs(
            &mut c,
            6,
            GpuEvidence::Unavailable(Unavailable::ClockDisjoint),
            roomy()
        )
        .over_frames,
        0
    );
    assert_eq!(high(&mut c, 7).over_frames, 1);
    let stale = Observation {
        state: key,
        frame: n(7),
        gpu: measure(0),
        memory: roomy(),
    };
    assert_eq!(c.observe(stale), Err(Error::ReplayOrOlder));
    assert_eq!(
        c.observe(Observation {
            state: StateKey {
                quality_revision: 1,
                ..key
            },
            frame: n(8),
            ..stale
        }),
        Err(Error::ForeignState)
    );
    assert_eq!(high(&mut c, 8).over_frames, 2);
    let p = proposal(high(&mut c, 9));
    assert_eq!(p.target(), Tier::Balanced);
    assert_eq!(p.cause(), Cause::GpuOverBudget);
    assert_eq!(c.active(), key);
    assert_eq!(c.pending(), Some(p));
    assert_eq!(
        high(&mut c, 10).decision,
        Decision::Hold(Hold::AwaitingOwner)
    );
    assert_eq!(
        c.rebind(
            settings(Mode::Adaptive),
            StateKey {
                device_epoch: n(2),
                ..key
            },
            None
        ),
        Err(Error::PendingProposal)
    );
    let actual = actual_change(p);
    assert_eq!(
        c.settle(
            p,
            Settlement::Applied {
                actual,
                frame: n(11)
            }
        ),
        Ok(Settled::Adopted)
    );
    assert_eq!(c.active(), actual);
    assert!(c.pending().is_none());
    assert_eq!(c.settings().requested_tier, Tier::Ultra);
    assert_eq!(
        c.settle(p, Settlement::Uncertain),
        Err(Error::StaleProposal)
    );
    assert_eq!(
        c.observe(Observation {
            state: key,
            frame: n(12),
            ..stale
        }),
        Err(Error::ForeignState)
    );
}
#[test]
fn sustained_headroom_cooldown_and_ceiling_prevent_oscillation() {
    let mut cfg = settings(Mode::Adaptive);
    cfg.requested_tier = Tier::Quality;
    let mut c = Controller::new(cfg, state(Tier::Balanced), None).unwrap();
    for f in 1..=29 {
        assert_eq!(low(&mut c, f).under_frames, f as u8);
    }
    assert_eq!(
        obs(&mut c, 30, measure(750_000), roomy()).decision,
        Decision::Hold(Hold::InBand)
    );
    for f in 31..60 {
        assert_eq!(low(&mut c, f).under_frames, (f - 30) as u8);
    }
    let up = proposal(low(&mut c, 60));
    assert_eq!(
        (up.target(), up.cause()),
        (Tier::Quality, Cause::SustainedHeadroom)
    );
    assert_eq!(
        c.settle(
            up,
            Settlement::Applied {
                actual: actual_change(up),
                frame: n(61)
            }
        ),
        Ok(Settled::Adopted)
    );
    assert_eq!(low(&mut c, 62).decision, Decision::Hold(Hold::AtCeiling));
    for f in 63..=181 {
        let d = high(&mut c, f);
        if f >= 65 {
            assert_eq!(d.decision, Decision::Hold(Hold::Cooldown));
        }
    }
    let p = proposal(high(&mut c, 182));
    assert_eq!(p.target(), Tier::Balanced);
    assert_eq!(
        c.settle(
            p,
            Settlement::RefusedUnchanged {
                actual: c.active(),
                frame: n(183)
            }
        ),
        Ok(Settled::Unchanged)
    );
    for f in 184..=220 {
        assert_eq!(low(&mut c, f).decision, Decision::Hold(Hold::AtCeiling));
    }
    assert_eq!(c.active().active_tier, Tier::Quality);
    assert_eq!(c.pending(), None);
}
#[test]
fn memory_headroom_requires_both_observations_and_reports_distinct_pressure() {
    let mut c = Controller::new(settings(Mode::Adaptive), state(Tier::Quality), None).unwrap();
    for f in 1..=100 {
        let x = obs(
            &mut c,
            f,
            measure(0),
            MemoryEvidence {
                owned_logical_bytes: Some(1),
                process: None,
            },
        );
        assert_eq!(x.memory.owned_over_limit, Some(false));
        assert_eq!(x.memory.process_over_budget, None);
        assert_eq!(
            x.decision,
            Decision::Hold(Hold::MemoryHeadroomUnknownOrInsufficient)
        );
    }
    let limit_eq = MemoryEvidence {
        owned_logical_bytes: Some(750),
        process: Some(ProcessVideoMemory {
            usage_bytes: 749,
            budget_bytes: n(1_000),
        }),
    };
    assert!(!limit_eq.classify(n(1_000)).qualified_headroom);
    let over = MemoryEvidence {
        owned_logical_bytes: Some(1_001),
        process: None,
    };
    let p = proposal(obs(
        &mut c,
        101,
        GpuEvidence::Unavailable(Unavailable::NativeQueryFailure),
        over,
    ));
    assert_eq!(p.cause(), Cause::OwnedLogicalLimit);
    assert_eq!(p.target(), Tier::Balanced);
    assert_eq!(
        c.settle(
            p,
            Settlement::Applied {
                actual: actual_change(p),
                frame: n(102)
            }
        ),
        Ok(Settled::Adopted)
    );
    let over = MemoryEvidence {
        owned_logical_bytes: None,
        process: Some(ProcessVideoMemory {
            usage_bytes: 1_001,
            budget_bytes: n(1_000),
        }),
    };
    // Independently observed memory pressure may conservatively downstep after a real ACK, even during timing cooldown.
    let p = proposal(obs(
        &mut c,
        103,
        GpuEvidence::Unavailable(Unavailable::NotMeasured),
        over,
    ));
    assert_eq!(p.cause(), Cause::ProcessBudgetPressure);
    assert_eq!(p.target(), Tier::Performance);
    assert_eq!(
        c.settle(
            p,
            Settlement::Applied {
                actual: actual_change(p),
                frame: n(104)
            }
        ),
        Ok(Settled::Adopted)
    );
    let d = obs(&mut c, 105, measure(0), over);
    assert_eq!(d.decision, Decision::Hold(Hold::UnderMemoryPressureAtFloor));
    let both = MemoryEvidence {
        owned_logical_bytes: Some(u64::MAX),
        process: Some(ProcessVideoMemory {
            usage_bytes: u64::MAX,
            budget_bytes: n(u64::MAX - 1),
        }),
    };
    assert_eq!(both.classify(n(u64::MAX - 1)).owned_over_limit, Some(true));
    assert_eq!(
        both.classify(n(u64::MAX - 1)).process_over_budget,
        Some(true)
    );
}
#[test]
fn old_tokens_cross_controller_and_uncertain_owner_settlements_fail_closed() {
    let cfg = settings(Mode::Adaptive);
    let key = state(Tier::Ultra);
    let mut c = Controller::new(cfg, key, None).unwrap();
    let mut other = Controller::new(cfg, key, None).unwrap();
    let p = down(&mut c, 1);
    let q = down(&mut other, 1);
    assert_eq!(p.serial(), q.serial());
    assert_ne!(p, q);
    assert_eq!(
        c.settle(q, Settlement::Uncertain),
        Err(Error::StaleProposal)
    );
    assert_eq!(c.pending(), Some(p));
    assert_eq!(
        c.settle(
            p,
            Settlement::Applied {
                actual: StateKey {
                    active_tier: Tier::Balanced,
                    ..actual_change(p)
                },
                frame: n(4)
            }
        ),
        Err(Error::InvalidSettlement)
    );
    assert!(c.needs_reconcile());
    assert_eq!(c.active(), key);
    assert_eq!(
        high(&mut c, 4).decision,
        Decision::Hold(Hold::ReconcileRequired)
    );
    assert_eq!(c.rebind(cfg, key, Some(n(4))), Err(Error::RebindNotFresh));
    assert_eq!(c.rebind(cfg, key, Some(n(5))), Ok(()));
    assert!(!c.needs_reconcile());
    assert_eq!(
        c.settle(p, Settlement::Uncertain),
        Err(Error::StaleProposal)
    );
    assert_eq!(
        c.rebind(
            cfg,
            StateKey {
                device_epoch: n(2),
                graph_generation: n(1),
                ..key
            },
            None
        ),
        Ok(())
    );
    let newer = down(&mut c, 1);
    assert!(newer.serial() > p.serial());
    assert_eq!(
        c.settle(newer, Settlement::Uncertain),
        Ok(Settled::ReconcileRequired)
    );
    assert!(c.needs_reconcile());
    assert_eq!(
        low(&mut c, 4).decision,
        Decision::Hold(Hold::ReconcileRequired)
    );
    // Explicit owner sees that actual quality was changed; no blind reissue.
    assert_eq!(c.rebind(cfg, actual_change(newer), Some(n(5))), Ok(()));
    assert_eq!(c.active().active_tier, Tier::Quality);
}
#[test]
fn config_mode_device_and_graph_generations_rebind_without_stale_mutations() {
    let old = state(Tier::Quality);
    let mut c = Controller::new(settings(Mode::Adaptive), old, None).unwrap();
    assert_eq!(high(&mut c, 1).over_frames, 1);
    let manual = Settings {
        requested_tier: Tier::Quality,
        mode: Mode::Manual,
        ..settings(Mode::Adaptive)
    };
    assert_eq!(
        c.rebind(manual, old, Some(n(2))),
        Err(Error::RebindNotFresh)
    );
    let active = StateKey {
        config_revision: 1,
        graph_generation: n(2),
        ..old
    };
    assert_eq!(c.rebind(manual, active, Some(n(2))), Ok(()));
    assert_eq!(high(&mut c, 3).decision, Decision::Hold(Hold::Manual));
    assert_eq!(
        c.rebind(
            manual,
            StateKey {
                graph_generation: n(1),
                ..active
            },
            Some(n(4))
        ),
        Err(Error::RebindNotFresh)
    );
    assert_eq!(
        c.rebind(
            manual,
            StateKey {
                config_revision: 0,
                ..active
            },
            Some(n(4))
        ),
        Err(Error::RebindNotFresh)
    );
    assert_eq!(
        c.rebind(
            manual,
            StateKey {
                adapter: Adapter::Warp,
                ..active
            },
            Some(n(4))
        ),
        Err(Error::RebindNotFresh)
    );
    let fresh = StateKey {
        device_epoch: n(2),
        graph_generation: n(1),
        config_revision: 0,
        quality_revision: 0,
        adapter: Adapter::Warp,
        ..active
    };
    assert_eq!(c.rebind(manual, fresh, None), Ok(()));
    assert_eq!(
        c.observe(Observation {
            state: active,
            frame: n(5),
            gpu: measure(0),
            memory: roomy()
        }),
        Err(Error::ForeignState)
    );
    assert_eq!(
        c.rebind(manual, active, Some(n(5))),
        Err(Error::RebindNotFresh)
    );
}
#[test]
fn ack_requires_exact_new_revision_graph_and_fresh_boundary_and_rejects_replayed_old_status() {
    for kind in 0..5 {
        let mut c = Controller::new(settings(Mode::Adaptive), state(Tier::Quality), None).unwrap();
        let p = down(&mut c, 1);
        let mut actual = actual_change(p);
        let mut frame = n(4);
        match kind {
            0 => actual.quality_revision = p.prior().quality_revision,
            1 => actual.config_revision += 1,
            2 => actual.device_epoch = n(2),
            3 => actual.adapter = Adapter::Warp,
            _ => frame = n(3),
        }
        assert_eq!(
            c.settle(p, Settlement::Applied { actual, frame }),
            Err(Error::InvalidSettlement)
        );
        assert_eq!(c.active(), p.prior());
        assert!(c.needs_reconcile());
    }
    let mut c = Controller::new(
        settings(Mode::Adaptive),
        StateKey {
            quality_revision: u64::MAX,
            ..state(Tier::Quality)
        },
        None,
    )
    .unwrap();
    assert_eq!(high(&mut c, 1).over_frames, 1);
    assert_eq!(high(&mut c, 2).over_frames, 2);
    assert_eq!(
        c.observe(Observation {
            state: c.active(),
            frame: n(3),
            gpu: measure(2_000_000),
            memory: roomy()
        }),
        Err(Error::Exhausted)
    );
    assert!(c.pending().is_none());
    assert!(c.needs_reconcile());
    let mut c = Controller::new(settings(Mode::Adaptive), state(Tier::Quality), None).unwrap();
    let p = down(&mut c, 1);
    assert_eq!(
        high(&mut c, 5).decision,
        Decision::Hold(Hold::AwaitingOwner)
    );
    assert_eq!(
        c.settle(
            p,
            Settlement::Applied {
                actual: actual_change(p),
                frame: n(4)
            }
        ),
        Err(Error::InvalidSettlement)
    );
    assert!(c.needs_reconcile());
}

#[test]
fn pending_and_invalid_never_invent_headroom_and_all_memory_pressure_modes_distinct() {
    let cfg = settings(Mode::Adaptive);
    let bad = Settings {
        max_owned_logical_bytes: n(MAX_OWNED_LOGICAL_BYTES + 1),
        ..cfg
    };
    assert!(matches!(
        Controller::new(bad, state(Tier::Quality), None),
        Err(Error::InvalidSettings)
    ));
    let mut c = Controller::new(cfg, state(Tier::Balanced), None).unwrap();
    for f in 1..=29 {
        assert_eq!(low(&mut c, f).under_frames, f as u8);
    }
    let pressure = MemoryEvidence {
        owned_logical_bytes: Some(1_001),
        process: Some(ProcessVideoMemory {
            usage_bytes: 1_001,
            budget_bytes: n(1_000),
        }),
    };
    assert_eq!(
        obs(
            &mut c,
            30,
            GpuEvidence::Unavailable(Unavailable::Pending),
            pressure
        )
        .decision,
        Decision::Hold(Hold::WaitingForTiming)
    );
    assert!(c.pending().is_none());
    assert_eq!(c.last_frame(), Some(n(29)));
    let invalid = obs(
        &mut c,
        30,
        GpuEvidence::Interval {
            start_tick: 3,
            end_tick: 1,
            frequency_hz: 1,
        },
        roomy(),
    );
    assert_eq!(invalid.decision, Decision::Hold(Hold::UnavailableTiming));
    assert_eq!(invalid.under_frames, 0);
    assert_eq!(low(&mut c, 31).under_frames, 1);
    let p = proposal(obs(
        &mut c,
        32,
        GpuEvidence::Unavailable(Unavailable::IncompleteScope),
        pressure,
    ));
    assert_eq!(p.cause(), Cause::BothMemoryLimits);
    assert_eq!(
        c.settle(
            p,
            Settlement::RefusedUnchanged {
                actual: StateKey {
                    active_tier: Tier::Performance,
                    ..p.prior()
                },
                frame: n(33)
            }
        ),
        Err(Error::InvalidSettlement)
    );
    assert!(c.needs_reconcile());
    assert_eq!(c.active(), p.prior());
}
#[test]
fn generation_frame_and_serial_exhaustion_cannot_admit_impossible_proposals() {
    let cfg = settings(Mode::Adaptive);
    let key = StateKey {
        graph_generation: n(2),
        ..state(Tier::Quality)
    };
    let mut c = Controller::new(cfg, key, None).unwrap();
    let p = down(&mut c, 1);
    assert_eq!(
        c.settle(
            p,
            Settlement::Applied {
                actual: StateKey {
                    graph_generation: n(1),
                    ..actual_change(p)
                },
                frame: n(4)
            }
        ),
        Err(Error::InvalidSettlement)
    );
    assert!(c.needs_reconcile());
    let mut c = Controller::new(cfg, key, Some(n(u64::MAX - 3))).unwrap();
    assert_eq!(high(&mut c, u64::MAX - 2).over_frames, 1);
    assert_eq!(high(&mut c, u64::MAX - 1).over_frames, 2);
    assert_eq!(
        c.observe(Observation {
            state: key,
            frame: n(u64::MAX),
            gpu: measure(2_000_000),
            memory: roomy()
        }),
        Err(Error::Exhausted)
    );
    assert!(c.pending().is_none() && c.needs_reconcile());
    let mut c = Controller::new(cfg, key, None).unwrap();
    c.last_serial = u64::MAX;
    assert_eq!(high(&mut c, 1).over_frames, 1);
    assert_eq!(high(&mut c, 2).over_frames, 2);
    assert_eq!(
        c.observe(Observation {
            state: key,
            frame: n(3),
            gpu: measure(2_000_000),
            memory: roomy()
        }),
        Err(Error::Exhausted)
    );
    assert!(c.pending().is_none() && c.needs_reconcile());
}

#[test]
fn native_discard_and_unsubmitted_invalidation_preserve_exact_no_fake_frame() {
    assert_eq!(
        GpuEvidence::Invalid(InvalidTiming::ZeroFrequency).classify(),
        Timing::Invalid(InvalidTiming::ZeroFrequency)
    );
    assert_eq!(
        GpuEvidence::Invalid(InvalidTiming::ReversedTicks).classify(),
        Timing::Invalid(InvalidTiming::ReversedTicks)
    );
    let mut c = Controller::new(settings(Mode::Adaptive), state(Tier::Quality), None).unwrap();
    assert_eq!(high(&mut c, 1).over_frames, 1);
    assert_eq!(high(&mut c, 2).over_frames, 2);
    c.invalidate_evidence();
    assert_eq!(c.last_frame(), Some(n(2)));
    let p = down(&mut c, 3);
    c.invalidate_evidence();
    assert_eq!(c.last_frame(), Some(n(5)));
    assert_eq!(c.pending(), Some(p));
    assert_eq!(
        c.settle(p, Settlement::Uncertain),
        Ok(Settled::ReconcileRequired)
    );
    c.invalidate_evidence();
    assert!(c.needs_reconcile());
}
