use gge_core::frame_graph::*;

const HDR: Shape = Shape {
    width: 64,
    height: 48,
    samples: 1,
    format: Format::Rgba32Float,
    domain: Domain::SceneLinearRec709,
};
const SDR: Shape = Shape {
    format: Format::Rgba8Unorm,
    domain: Domain::DisplayEncodedSrgb,
    ..HDR
};
const fn r(id: u16, shape: Shape, storage: Storage) -> Resource {
    Resource {
        id: ResourceId(id),
        shape,
        storage,
    }
}
const fn p(id: u16, expected: Shape) -> Port {
    Port {
        id: ResourceId(id),
        expected,
    }
}
fn pass<'a>(id: u16, reads: &'a [Port], writes: &'a [Port], after: &'a [PassId]) -> Pass<'a> {
    Pass {
        id: PassId(id),
        name: "fixture pass",
        reads,
        writes,
        after,
        variants: Variants::ALL,
    }
}
fn v(n: u8) -> Variant {
    Variant::new(n).unwrap()
}
fn life(plan: &Compiled, n: u16) -> Lifetime {
    *plan
        .lifetimes
        .iter()
        .find(|interval| interval.resource == ResourceId(n))
        .unwrap()
}

#[test]
fn own_synthetic_post_contract_orders_data_not_declarations() {
    let resources = [
        r(0, HDR, Storage::Input { backing: 11 }),
        r(1, HDR, Storage::Transient),
        r(2, SDR, Storage::ExternalOutput { backing: 22 }),
        r(3, HDR, Storage::PreviousHistory { backing: 33 }),
        r(4, HDR, Storage::NextHistory),
    ];
    let a_read = [p(0, HDR), p(3, HDR)];
    let a_write = [p(1, HDR)];
    let b_read = [p(1, HDR)];
    let b_write = [p(2, SDR)];
    let c_write = [p(4, HDR)];
    let after = [PassId(10)];
    let a = pass(10, &a_read, &a_write, &[]);
    let b = pass(1, &b_read, &b_write, &after); // implicit + explicit edge counted once
    let c = pass(3, &b_read, &c_write, &[]);
    let outputs = [ResourceId(2), ResourceId(4)];
    let plan = compile(&resources, &[c, b, a], &outputs, v(0)).unwrap();
    assert_eq!(plan.order, [PassId(10), PassId(1), PassId(3)]);
    let mut reversed = resources;
    reversed.reverse();
    assert_eq!(
        plan,
        compile(&reversed, &[a, c, b], &outputs, v(0)).unwrap()
    );
    assert_eq!(
        life(&plan, 1),
        (Lifetime {
            resource: ResourceId(1),
            first: 0,
            last: 2,
            transient_slot: Some(0)
        })
    );
    assert_eq!(life(&plan, 2).last, 3);
    assert_eq!(life(&plan, 4).transient_slot, None);
    assert_eq!(life(&plan, 4).last, 3);
}

#[test]
fn variant_can_import_only_or_pick_exactly_one_alternative_producer() {
    let resources = [
        r(0, SDR, Storage::Input { backing: 1 }),
        r(1, SDR, Storage::ExternalOutput { backing: 2 }),
    ];
    let reads = [p(0, SDR)];
    let writes = [p(1, SDR)];
    let a = Pass {
        variants: Variants::only(v(2)).union(Variants::only(v(31))),
        ..pass(12, &reads, &writes, &[])
    };
    let b = Pass {
        variants: Variants::only(v(3)),
        ..pass(8, &reads, &writes, &[])
    };
    let out = [ResourceId(1)];
    for n in [2, 31] {
        assert_eq!(
            compile(&resources, &[b, a], &out, v(n)).unwrap().order,
            [PassId(12)]
        );
    }
    assert_eq!(
        compile(&resources, &[a, b], &out, v(3)).unwrap().order,
        [PassId(8)]
    );
    let off = compile(&resources, &[a, b], &[ResourceId(0)], v(0)).unwrap();
    assert!(off.order.is_empty());
    assert_eq!(off.transient_slot_count, 0);
    assert_eq!(
        life(&off, 0),
        (Lifetime {
            resource: ResourceId(0),
            first: 0,
            last: 0,
            transient_slot: None
        })
    );
    assert_eq!(
        compile(&resources, &[a, b], &out, v(0)),
        Err(PlanError::Uninitialized {
            pass: None,
            resource: out[0]
        })
    );
    assert!(Variant::new(32).is_none());
}

#[test]
fn reject_cycle_stale_dependency_and_duplicate_or_undefined_origin() {
    let resources = [r(1, HDR, Storage::Transient), r(2, HDR, Storage::Transient)];
    let one = [p(1, HDR)];
    let two = [p(2, HDR)];
    let a = pass(3, &one, &two, &[]);
    let b = pass(9, &two, &one, &[]);
    assert_eq!(
        compile(&resources, &[a, b], &[], v(0)),
        Err(PlanError::Cycle)
    );
    assert_eq!(
        compile(&resources, &[a], &[], v(0)),
        Err(PlanError::Uninitialized {
            pass: Some(PassId(3)),
            resource: ResourceId(1)
        })
    );
    let same = pass(8, &[], &two, &[]);
    assert_eq!(
        compile(&resources, &[same, a], &[], v(0)),
        Err(PlanError::MultipleWriters(
            ResourceId(2),
            PassId(3),
            PassId(8)
        ))
    );
    let c = Pass {
        variants: Variants::only(v(1)),
        ..pass(5, &[], &one, &[])
    };
    let d = pass(6, &[], &two, &[PassId(5)]);
    assert_eq!(
        compile(&resources, &[c, d], &[], v(0)),
        Err(PlanError::InactiveDependency(PassId(6), PassId(5)))
    );
    assert_eq!(
        compile(&resources, &[d], &[], v(0)),
        Err(PlanError::UnknownDependency(PassId(6), PassId(5)))
    );
    let e = pass(6, &[], &two, &[PassId(5), PassId(5)]);
    assert_eq!(
        compile(&resources, &[e, c], &[], v(1)),
        Err(PlanError::DuplicateDependency(PassId(6), PassId(5)))
    );
    assert_eq!(
        compile(&resources, &[pass(4, &[], &one, &[PassId(4)])], &[], v(0)),
        Err(PlanError::Cycle)
    );
}

#[test]
fn reject_alias_readonly_or_ambiguous_whole_resource_import_even_if_shapes_differ() {
    let original = r(1, HDR, Storage::Input { backing: 101 });
    let target = r(2, SDR, Storage::ExternalOutput { backing: 101 });
    assert_eq!(
        compile(&[original, target], &[], &[], v(0)),
        Err(PlanError::AmbiguousBacking(ResourceId(1), ResourceId(2)))
    );
    let mut h = original;
    h.storage = Storage::PreviousHistory { backing: 0 };
    assert_eq!(
        compile(&[h], &[], &[], v(0)),
        Err(PlanError::InvalidBacking(ResourceId(1)))
    );
    let one = [p(1, HDR)];
    assert_eq!(
        compile(&[original], &[pass(3, &one, &one, &[])], &[], v(0)),
        Err(PlanError::ReadWriteAlias(PassId(3), ResourceId(1)))
    );
    for storage in [
        Storage::Input { backing: 7 },
        Storage::PreviousHistory { backing: 8 },
    ] {
        assert_eq!(
            compile(&[r(1, HDR, storage)], &[pass(3, &[], &one, &[])], &[], v(0)),
            Err(PlanError::ReadOnlyImport(PassId(3), ResourceId(1)))
        );
    }
    let dup = [one[0], one[0]];
    assert_eq!(
        compile(&[original], &[pass(3, &dup, &[], &[])], &[], v(0)),
        Err(PlanError::DuplicatePort(PassId(3), ResourceId(1)))
    );
}

#[test]
fn require_exact_extent_sample_count_format_and_semantic_domain() {
    let input = r(1, HDR, Storage::Input { backing: 123 });
    for mismatch in [
        Shape { width: 63, ..HDR },
        Shape { height: 47, ..HDR },
        Shape { samples: 4, ..HDR },
        SDR,
        Shape {
            format: Format::Rgba16Float,
            ..HDR
        },
        Shape {
            domain: Domain::WorldNormalAndValid,
            ..HDR
        },
    ] {
        assert_eq!(
            compile(&[input], &[pass(4, &[p(1, mismatch)], &[], &[])], &[], v(0)),
            Err(PlanError::ShapeMismatch(PassId(4), ResourceId(1)))
        );
    }
    let depth = Shape {
        format: Format::R32DepthFamily,
        domain: Domain::DeviceDepthLess,
        ..HDR
    };
    assert_eq!(
        compile(
            &[r(1, depth, Storage::Input { backing: 9 })],
            &[pass(
                4,
                &[p(
                    1,
                    Shape {
                        domain: Domain::DeviceDepthReversed,
                        ..depth
                    }
                )],
                &[],
                &[]
            )],
            &[],
            v(0)
        ),
        Err(PlanError::ShapeMismatch(PassId(4), ResourceId(1)))
    );
    for bad in [
        Shape { width: 0, ..HDR },
        Shape {
            height: 16385,
            ..HDR
        },
        Shape { samples: 3, ..HDR },
        Shape {
            format: Format::R32Uint,
            ..HDR
        },
        Shape {
            format: Format::Rgba8Unorm,
            domain: Domain::UvMotionStatus,
            ..HDR
        },
    ] {
        assert_eq!(
            compile(&[r(1, bad, Storage::Transient)], &[], &[], v(0)),
            Err(PlanError::InvalidShape(ResourceId(1)))
        );
    }
}

#[test]
fn transient_reuse_has_strictly_disjoint_lifetimes_and_exact_shape() {
    let shapes = [
        HDR,
        HDR,
        HDR,
        Shape {
            format: Format::Rgba16Float,
            ..HDR
        },
    ];
    let res: Vec<_> = shapes
        .iter()
        .enumerate()
        .map(|(i, &s)| r(i as u16, s, Storage::Transient))
        .collect();
    let a = [p(0, HDR)];
    let b = [p(1, HDR)];
    let c = [p(2, HDR)];
    let d = [p(3, shapes[3])];
    let passes = [
        pass(0, &[], &a, &[]),
        pass(1, &a, &b, &[]),
        pass(2, &b, &c, &[]),
        pass(3, &c, &d, &[]),
    ];
    let result = compile(&res, &passes, &[ResourceId(3)], v(0)).unwrap();
    assert_eq!(result.transient_slot_count, 3);
    assert_eq!(life(&result, 0).transient_slot, Some(0));
    assert_eq!(life(&result, 1).transient_slot, Some(1)); // read/write meet in pass 1
    assert_eq!(life(&result, 2).transient_slot, Some(0));
    assert_eq!(life(&result, 3).transient_slot, Some(2)); // dead storage, wrong format
    let keep = compile(&res, &passes, &[ResourceId(0), ResourceId(3)], v(0)).unwrap();
    assert_ne!(life(&keep, 0).transient_slot, life(&keep, 2).transient_slot);
    assert_eq!(life(&keep, 0).last, 4);
}

#[test]
fn bound_inputs_reject_unknown_ids_and_inactive_structural_typos() {
    let base = r(8, HDR, Storage::Input { backing: 1 });
    let reads = [p(8, HDR)];
    let one = pass(2, &reads, &[], &[]);
    assert_eq!(
        compile(&[base, base], &[], &[], v(0)),
        Err(PlanError::DuplicateResource(base.id))
    );
    assert_eq!(
        compile(&[base], &[one, one], &[], v(0)),
        Err(PlanError::DuplicatePass(PassId(2)))
    );
    assert_eq!(
        compile(&[base], &[], &[base.id, base.id], v(0)),
        Err(PlanError::DuplicateExport(base.id))
    );
    assert_eq!(
        compile(&[base], &[], &[ResourceId(3)], v(0)),
        Err(PlanError::UnknownResource {
            pass: None,
            resource: ResourceId(3)
        })
    );
    let ghost = [p(2, HDR)];
    let dormant = Pass {
        variants: Variants::only(v(9)),
        ..pass(5, &ghost, &[], &[])
    };
    assert_eq!(
        compile(&[base], &[dormant], &[], v(0)),
        Err(PlanError::UnknownResource {
            pass: Some(PassId(5)),
            resource: ResourceId(2)
        })
    );
    assert_eq!(
        compile(
            &[base],
            &[Pass {
                name: "\nfoo",
                ..one
            }],
            &[],
            v(0)
        ),
        Err(PlanError::InvalidPass(PassId(2)))
    );
    assert_eq!(
        compile(&[base], &[pass(5, &[], &[], &[])], &[], v(0)),
        Err(PlanError::InvalidPass(PassId(5)))
    );
    assert_eq!(
        compile(&[base], &[one; MAX_PASSES + 1], &[], v(0)),
        Err(PlanError::Limit)
    );
    assert_eq!(
        compile(&[base; MAX_RESOURCES + 1], &[], &[], v(0)),
        Err(PlanError::Limit)
    );
    assert_eq!(
        compile(
            &[base],
            &[pass(5, &[reads[0]; MAX_PORTS_PER_PASS + 1], &[], &[])],
            &[],
            v(0)
        ),
        Err(PlanError::Limit)
    );
    assert_eq!(
        compile(
            &[base],
            &[pass(5, &reads, &[], &[PassId(2); MAX_AFTER + 1])],
            &[],
            v(0)
        ),
        Err(PlanError::Limit)
    );
}
