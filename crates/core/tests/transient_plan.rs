use gge_core::{frame_graph::*, transient_plan::*};

const SDR: Shape = Shape {
    width: 2,
    height: 2,
    samples: 1,
    format: Format::Rgba8Unorm,
    domain: Domain::DisplayEncodedSrgb,
};
const HDR: Shape = Shape {
    format: Format::Rgba32Float,
    domain: Domain::SceneLinearRec709,
    ..SDR
};
const NORMAL: Shape = Shape {
    domain: Domain::WorldNormalAndValid,
    ..HDR
};
const fn resource(id: u16, shape: Shape, storage: Storage) -> Resource {
    Resource {
        id: ResourceId(id),
        shape,
        storage,
    }
}
const fn port(id: u16, expected: Shape) -> Port {
    Port {
        id: ResourceId(id),
        expected,
    }
}
fn pass<'a>(id: u16, reads: &'a [Port], writes: &'a [Port]) -> Pass<'a> {
    Pass {
        id: PassId(id),
        name: "scratch fixture",
        reads,
        writes,
        after: &[],
        variants: Variants::ALL,
    }
}
fn v(n: u8) -> Variant {
    Variant::new(n).unwrap()
}

#[test]
fn checked_shapes_and_inclusive_intervals_preserve_exact_scratch_ports() {
    let resources = [
        resource(0, HDR, Storage::Input { backing: 10 }),
        resource(1, HDR, Storage::Transient),
        resource(2, HDR, Storage::Transient),
        resource(3, HDR, Storage::Transient),
        resource(4, NORMAL, Storage::Transient), // same native format, different domain
        resource(5, HDR, Storage::PreviousHistory { backing: 11 }),
        resource(6, HDR, Storage::NextHistory),
        resource(7, HDR, Storage::Retained),
        resource(8, HDR, Storage::ExternalOutput { backing: 12 }),
    ];
    let i = [port(0, HDR)];
    let a = [port(1, HDR)];
    let b = [port(2, HDR)];
    let c = [port(3, HDR)];
    let d = [port(4, NORMAL), port(8, HDR)];
    let history = [port(3, HDR), port(5, HDR)];
    let end = [port(4, NORMAL)];
    let writes = [port(6, HDR), port(7, HDR)];
    let passes = [
        pass(0, &i, &a),
        pass(1, &a, &b),
        pass(2, &b, &c),
        pass(3, &history, &d),
        pass(4, &end, &writes),
    ];
    let exports = [ResourceId(6), ResourceId(7), ResourceId(8)];
    let compiled = compile(&resources, &passes, &exports, v(0)).unwrap();
    let plan = CheckedTransientPlan::new(&resources, &passes, &exports, v(0), &compiled).unwrap();
    assert_eq!(plan.slot_shapes(), [HDR, HDR, NORMAL]);
    let assignments = plan.assignments();
    assert_eq!(assignments.len(), 4);
    assert_eq!(
        assignments
            .iter()
            .map(|a| (a.resource.0, a.slot, a.first, a.last))
            .collect::<Vec<_>>(),
        [(1, 0, 0, 1), (2, 1, 1, 2), (3, 0, 2, 3), (4, 2, 3, 4)]
    );
    assert_eq!(
        plan.passes()[1].entries().collect::<Vec<_>>(),
        [
            (
                Access {
                    resource: ResourceId(1),
                    shape: HDR,
                    kind: AccessKind::Read
                },
                0
            ),
            (
                Access {
                    resource: ResourceId(2),
                    shape: HDR,
                    kind: AccessKind::Write
                },
                1
            ),
        ]
    );
    assert_eq!(plan.passes()[3].requests().len(), 2); // no history or external port
    assert_eq!(plan.passes()[4].requests().len(), 1); // no retained/next-history port
}

#[test]
fn forged_public_compiled_value_never_authorizes_setup() {
    let resources = [
        resource(0, SDR, Storage::Input { backing: 1 }),
        resource(1, SDR, Storage::Transient),
        resource(2, SDR, Storage::Transient),
    ];
    let input = [port(0, SDR)];
    let a = [port(1, SDR)];
    let b = [port(2, SDR)];
    let passes = [pass(0, &input, &a), pass(1, &a, &b)];
    let good = compile(&resources, &passes, &[], v(0)).unwrap();
    let mut variants = Vec::new();
    let mut p = good.clone();
    p.order.reverse();
    variants.push(p);
    let mut p = good.clone();
    p.transient_slot_count = usize::MAX;
    variants.push(p);
    let mut p = good.clone();
    p.lifetimes
        .iter_mut()
        .find(|l| l.resource == ResourceId(2))
        .unwrap()
        .transient_slot = Some(0);
    variants.push(p); // same-pass read/write alias
    let mut p = good.clone();
    p.lifetimes
        .iter_mut()
        .find(|l| l.resource == ResourceId(1))
        .unwrap()
        .last = 0;
    variants.push(p); // forged shortened lifetime
    let mut p = good.clone();
    p.lifetimes
        .iter_mut()
        .find(|l| l.resource == ResourceId(0))
        .unwrap()
        .transient_slot = Some(0);
    variants.push(p); // import may not have a pool slot
    let mut p = good.clone();
    p.lifetimes.pop();
    variants.push(p);
    for forged in variants {
        assert_eq!(
            CheckedTransientPlan::new(&resources, &passes, &[], v(0), &forged),
            Err(TransientPlanError::CompiledMismatch)
        );
    }
    let wrong = [port(1, HDR)];
    let invalid = [pass(0, &input, &wrong)];
    assert!(matches!(
        CheckedTransientPlan::new(&resources, &invalid, &[], v(0), &good),
        Err(TransientPlanError::Compile(PlanError::ShapeMismatch(..)))
    ));
}

#[test]
fn off_variant_has_no_scratch_and_exported_scratch_is_explicitly_out_of_scope() {
    let resources = [
        resource(0, SDR, Storage::Input { backing: 1 }),
        resource(1, SDR, Storage::Transient),
    ];
    let input = [port(0, SDR)];
    let a = [port(1, SDR)];
    let passes = [Pass {
        variants: Variants::only(v(1)),
        ..pass(0, &input, &a)
    }];
    let original = [ResourceId(0)];
    let off = compile(&resources, &passes, &original, v(0)).unwrap();
    let plan = CheckedTransientPlan::new(&resources, &passes, &original, v(0), &off).unwrap();
    assert!(plan.slot_shapes().is_empty());
    assert!(plan.assignments().is_empty());
    assert!(plan.passes().is_empty());

    let scratch = [ResourceId(1)];
    let on = compile(&resources, &passes, &scratch, v(1)).unwrap();
    assert_eq!(
        CheckedTransientPlan::new(&resources, &passes, &scratch, v(1), &on),
        Err(TransientPlanError::ExportedScratch(ResourceId(1)))
    );
}
