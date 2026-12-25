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

#[test]
fn exact_internal_histogram_and_meter_shapes_are_not_texture_alias_or_export_authority() {
    let histogram = Shape {
        width: 256,
        height: 1,
        samples: 1,
        format: Format::R32Uint,
        domain: Domain::LuminanceHistogram,
    };
    let meter = Shape {
        width: 1,
        height: 1,
        samples: 1,
        format: Format::Rgba32Float,
        domain: Domain::ExposureMeter,
    };
    let resources = [
        r(0, HDR, Storage::Input { backing: 11 }),
        r(1, histogram, Storage::Retained),
        r(2, meter, Storage::NextHistory),
        r(3, SDR, Storage::Retained),
    ];
    let h_read = [p(0, HDR)];
    let h_write = [p(1, histogram)];
    let e_read = [p(1, histogram)];
    let e_write = [p(2, meter)];
    let c_read = [p(0, HDR), p(2, meter)];
    let c_write = [p(3, SDR)];
    let passes = [
        pass(3, &c_read, &c_write, &[]),
        pass(2, &e_read, &e_write, &[]),
        pass(1, &h_read, &h_write, &[]),
    ];
    let compiled = compile(&resources, &passes, &[ResourceId(3)], v(0)).unwrap();
    assert_eq!(compiled.order, [PassId(1), PassId(2), PassId(3)]);
    assert_eq!(life(&compiled, 1).transient_slot, None);
    assert_eq!(compiled.transient_slot_count, 0);
    for storage in [
        Storage::Input { backing: 19 },
        Storage::Transient,
        Storage::PreviousHistory { backing: 19 },
        Storage::NextHistory,
        Storage::ExternalOutput { backing: 19 },
    ] {
        let mut bad = resources;
        bad[1].storage = storage;
        assert_eq!(
            compile(&bad, &passes, &[ResourceId(3)], v(0)),
            Err(PlanError::InternalOnly(ResourceId(1)))
        );
    }
    assert_eq!(
        compile(&resources, &passes, &[ResourceId(1)], v(0)),
        Err(PlanError::InternalOnly(ResourceId(1)))
    );
    for shape in [
        Shape {
            width: 255,
            ..histogram
        },
        Shape {
            height: 2,
            ..histogram
        },
        Shape {
            samples: 2,
            ..histogram
        },
        Shape {
            format: Format::Rgba32Float,
            ..histogram
        },
    ] {
        let mut bad = resources;
        bad[1].shape = shape;
        assert_eq!(
            compile(&bad, &passes, &[ResourceId(3)], v(0)),
            Err(PlanError::InvalidShape(ResourceId(1)))
        );
    }
    for storage in [
        Storage::Input { backing: 19 },
        Storage::Transient,
        Storage::Retained,
        Storage::ExternalOutput { backing: 19 },
    ] {
        let mut bad = resources;
        bad[2].storage = storage;
        assert_eq!(
            compile(&bad, &passes, &[ResourceId(3)], v(0)),
            Err(PlanError::InternalOnly(ResourceId(2)))
        );
    }
    let mut bad = resources;
    bad[2].shape.width = 2;
    assert_eq!(
        compile(&bad, &passes, &[ResourceId(3)], v(0)),
        Err(PlanError::InvalidShape(ResourceId(2)))
    );
    let mut bad = resources;
    bad[1].shape.domain = Domain::VisibleWaterMask;
    assert!(matches!(
        compile(&bad, &passes, &[ResourceId(3)], v(0)),
        Err(PlanError::ShapeMismatch(_, ResourceId(1)))
    ));
}

#[test]
fn exact_owned_ao_domains_do_not_alias_generic_color_or_external_history() {
    let ambient = Shape {
        domain: Domain::DiffuseAmbient,
        ..HDR
    };
    let factor = Shape {
        domain: Domain::AmbientOcclusionFactor,
        ..HDR
    };
    let metric = Shape {
        domain: Domain::MetricViewPosition,
        ..HDR
    };
    let diagnostic = Shape {
        domain: Domain::AmbientOcclusionDiagnostic,
        ..HDR
    };
    let decl = [
        r(0, HDR, Storage::Input { backing: 10 }),
        r(1, ambient, Storage::Input { backing: 11 }),
        r(2, factor, Storage::Retained),
        r(3, metric, Storage::Transient),
        r(4, factor, Storage::NextHistory),
        r(5, diagnostic, Storage::Retained),
        r(6, HDR, Storage::Retained),
    ];
    let gread = [p(0, HDR)];
    let gwrite = [p(2, factor), p(3, metric)];
    let rread = [p(2, factor), p(3, metric)];
    let rwrite = [p(4, factor), p(5, diagnostic)];
    let cread = [p(0, HDR), p(1, ambient), p(4, factor)];
    let cwrite = [p(6, HDR)];
    let passes = [
        pass(3, &cread, &cwrite, &[]),
        pass(1, &gread, &gwrite, &[]),
        pass(2, &rread, &rwrite, &[]),
    ];
    assert_eq!(
        compile(&decl, &passes, &[ResourceId(6)], v(0))
            .unwrap()
            .order,
        [PassId(1), PassId(2), PassId(3)]
    );
    for (index, storage) in [
        (1, Storage::Retained),
        (2, Storage::Input { backing: 12 }),
        (2, Storage::ExternalOutput { backing: 13 }),
        (3, Storage::PreviousHistory { backing: 14 }),
        (5, Storage::NextHistory),
    ] {
        let mut bad = decl;
        bad[index].storage = storage;
        assert_eq!(
            compile(&bad, &passes, &[ResourceId(6)], v(0)),
            Err(PlanError::InternalOnly(ResourceId(index as u16)))
        );
    }
    for index in 1..=5 {
        assert_eq!(
            compile(&decl, &passes, &[ResourceId(index)], v(0)),
            Err(PlanError::InternalOnly(ResourceId(index)))
        );
    }
    for shape in [
        Shape {
            samples: 2,
            ..factor
        },
        Shape {
            format: Format::Rgba16Float,
            ..factor
        },
        Shape {
            width: 4097,
            ..factor
        },
        Shape {
            width: 1024,
            height: 257,
            ..factor
        },
    ] {
        let mut bad = decl;
        bad[2].shape = shape;
        assert_eq!(
            compile(&bad, &passes, &[ResourceId(6)], v(0)),
            Err(PlanError::InvalidShape(ResourceId(2)))
        );
    }
    let mut bad = decl;
    bad[2].shape.domain = Domain::SceneLinearRec709;
    assert!(matches!(
        compile(&bad, &passes, &[ResourceId(6)], v(0)),
        Err(PlanError::ShapeMismatch(_, ResourceId(2)))
    ));
}

#[test]
fn exact_owned_ssr_domains_preserve_material_hit_and_signal_authority() {
    let material = Shape {
        domain: Domain::ReflectionMaterial,
        ..HDR
    };
    let hit = Shape {
        domain: Domain::ReflectionHit,
        ..HDR
    };
    let signal = Shape {
        domain: Domain::ReflectionSignal,
        ..HDR
    };
    let diag = Shape {
        domain: Domain::ReflectionDiagnostic,
        ..HDR
    };
    let decl = [
        r(0, HDR, Storage::Input { backing: 10 }),
        r(1, material, Storage::NextHistory),
        r(2, signal, Storage::Transient),
        r(3, hit, Storage::NextHistory),
        r(4, signal, Storage::NextHistory),
        r(5, diag, Storage::Retained),
        r(6, HDR, Storage::Retained),
    ];
    let geo_w = [p(1, material)];
    let trace_r = [p(0, HDR), p(1, material)];
    let trace_w = [p(2, signal), p(3, hit)];
    let resolve_r = [p(2, signal), p(3, hit), p(1, material)];
    let resolve_w = [p(4, signal), p(5, diag)];
    let compose_r = [p(0, HDR), p(1, material), p(4, signal)];
    let compose_w = [p(6, HDR)];
    let passes = [
        pass(4, &compose_r, &compose_w, &[]),
        pass(1, &[], &geo_w, &[]),
        pass(3, &resolve_r, &resolve_w, &[]),
        pass(2, &trace_r, &trace_w, &[]),
    ];
    assert_eq!(
        compile(&decl, &passes, &[ResourceId(6)], v(0))
            .unwrap()
            .order,
        [PassId(1), PassId(2), PassId(3), PassId(4)]
    );
    for (index, storage) in [
        (1, Storage::Input { backing: 11 }),
        (1, Storage::Retained),
        (2, Storage::Input { backing: 12 }),
        (3, Storage::Transient),
        (3, Storage::Retained),
        (3, Storage::ExternalOutput { backing: 13 }),
        (5, Storage::NextHistory),
        (5, Storage::PreviousHistory { backing: 14 }),
    ] {
        let mut bad = decl;
        bad[index].storage = storage;
        assert_eq!(
            compile(&bad, &passes, &[ResourceId(6)], v(0)),
            Err(PlanError::InternalOnly(ResourceId(index as u16)))
        );
    }
    for index in 1..=5 {
        assert_eq!(
            compile(&decl, &passes, &[ResourceId(index)], v(0)),
            Err(PlanError::InternalOnly(ResourceId(index)))
        );
    }
    for shape in [
        Shape {
            samples: 2,
            ..material
        },
        Shape {
            format: Format::Rgba16Float,
            ..material
        },
        Shape {
            width: 4097,
            ..material
        },
        Shape {
            width: 1024,
            height: 257,
            ..material
        },
    ] {
        let mut bad = decl;
        bad[1].shape = shape;
        assert_eq!(
            compile(&bad, &passes, &[ResourceId(6)], v(0)),
            Err(PlanError::InvalidShape(ResourceId(1)))
        );
    }
    let mut bad = decl;
    bad[3].shape.domain = Domain::ReflectionSignal;
    assert!(matches!(
        compile(&bad, &passes, &[ResourceId(6)], v(0)),
        Err(PlanError::ShapeMismatch(_, ResourceId(3)))
    ));
}

#[test]
fn exact_owned_diffuse_lanes_distinguish_direct_albedo_aperture_and_bounce_sky_history() {
    let direct = Shape {
        domain: Domain::DirectDiffuseRadiance,
        ..HDR
    };
    let albedo = Shape {
        domain: Domain::DiffuseAlbedo,
        ..HDR
    };
    let sky = Shape {
        domain: Domain::VisibleSkyRadiance,
        ..HDR
    };
    let bounce = Shape {
        domain: Domain::DiffuseBounceSignal,
        ..HDR
    };
    let skylight = Shape {
        domain: Domain::DiffuseSkySignal,
        ..HDR
    };
    let gather_diag = Shape {
        domain: Domain::DiffuseGatherDiagnostic,
        ..HDR
    };
    let temporal_diag = Shape {
        domain: Domain::DiffuseTemporalDiagnostic,
        ..HDR
    };
    let decl = [
        r(0, HDR, Storage::Input { backing: 10 }),
        r(1, direct, Storage::Input { backing: 11 }),
        r(2, sky, Storage::Input { backing: 12 }),
        r(3, albedo, Storage::NextHistory),
        r(4, bounce, Storage::Retained),
        r(5, skylight, Storage::Transient),
        r(6, gather_diag, Storage::Retained),
        r(7, bounce, Storage::NextHistory),
        r(8, skylight, Storage::NextHistory),
        r(9, temporal_diag, Storage::Retained),
        r(10, HDR, Storage::Retained),
    ];
    let gw = [p(3, albedo)];
    let gather_r = [p(1, direct), p(2, sky), p(3, albedo)];
    let gather_w = [p(4, bounce), p(5, skylight), p(6, gather_diag)];
    let resolve_r = [p(4, bounce), p(5, skylight), p(3, albedo)];
    let resolve_w = [p(7, bounce), p(8, skylight), p(9, temporal_diag)];
    let compose_r = [p(0, HDR), p(7, bounce), p(8, skylight)];
    let compose_w = [p(10, HDR)];
    let passes = [
        pass(4, &compose_r, &compose_w, &[]),
        pass(1, &[], &gw, &[]),
        pass(3, &resolve_r, &resolve_w, &[]),
        pass(2, &gather_r, &gather_w, &[]),
    ];
    assert_eq!(
        compile(&decl, &passes, &[ResourceId(10)], v(0))
            .unwrap()
            .order,
        [PassId(1), PassId(2), PassId(3), PassId(4)]
    );
    for (index, storage) in [
        (1, Storage::Retained),
        (2, Storage::NextHistory),
        (3, Storage::Input { backing: 13 }),
        (3, Storage::Transient),
        (4, Storage::Input { backing: 14 }),
        (5, Storage::ExternalOutput { backing: 15 }),
        (6, Storage::NextHistory),
        (9, Storage::PreviousHistory { backing: 16 }),
    ] {
        let mut bad = decl;
        bad[index].storage = storage;
        assert_eq!(
            compile(&bad, &passes, &[ResourceId(10)], v(0)),
            Err(PlanError::InternalOnly(ResourceId(index as u16)))
        );
    }
    for i in 1..=9 {
        assert_eq!(
            compile(&decl, &passes, &[ResourceId(i)], v(0)),
            Err(PlanError::InternalOnly(ResourceId(i)))
        );
    }
    for (index, shape) in [
        (5, bounce),
        (1, skylight),
        (6, temporal_diag),
        (9, gather_diag),
    ] {
        let mut bad = decl;
        bad[index].shape = shape;
        if index == 1 {
            bad[index].storage = Storage::Retained;
        }
        assert!(
            matches!(compile(&bad,&passes,&[ResourceId(10)],v(0)),Err(PlanError::ShapeMismatch(_,id)) if id==ResourceId(index as u16))
        );
    }
    for shape in [
        Shape {
            samples: 2,
            ..bounce
        },
        Shape {
            format: Format::Rgba16Float,
            ..bounce
        },
        Shape {
            width: 4097,
            ..bounce
        },
        Shape {
            width: 1024,
            height: 257,
            ..bounce
        },
    ] {
        let mut bad = decl;
        bad[4].shape = shape;
        assert_eq!(
            compile(&bad, &passes, &[ResourceId(10)], v(0)),
            Err(PlanError::InvalidShape(ResourceId(4)))
        );
    }
}

#[test]
fn exact_contact_domains_preserve_direct_masks_and_non_exportable_blocker_history() {
    let direct = Shape {
        domain: Domain::ContactDirectComponent,
        ..HDR
    };
    let mask = Shape {
        domain: Domain::ContactMask,
        ..HDR
    };
    let signal = Shape {
        domain: Domain::ContactShadowSignal,
        ..HDR
    };
    let blocker = Shape {
        domain: Domain::ContactBlocker,
        ..HDR
    };
    let trace_diag = Shape {
        domain: Domain::ContactTraceDiagnostic,
        ..HDR
    };
    let temporal_diag = Shape {
        domain: Domain::ContactTemporalDiagnostic,
        ..HDR
    };
    let decl = [
        r(0, HDR, Storage::Input { backing: 10 }),
        r(1, direct, Storage::Input { backing: 11 }),
        r(2, mask, Storage::NextHistory),
        r(3, signal, Storage::Retained),
        r(4, blocker, Storage::NextHistory),
        r(5, trace_diag, Storage::Transient),
        r(6, signal, Storage::NextHistory),
        r(7, temporal_diag, Storage::Retained),
        r(8, HDR, Storage::Retained),
    ];
    let geo_w = [p(2, mask)];
    let trace_r = [p(0, HDR), p(1, direct), p(2, mask)];
    let trace_w = [p(3, signal), p(4, blocker), p(5, trace_diag)];
    let resolve_r = [p(3, signal), p(4, blocker), p(2, mask)];
    let resolve_w = [p(6, signal), p(7, temporal_diag)];
    let compose_r = [p(0, HDR), p(1, direct), p(2, mask), p(6, signal)];
    let compose_w = [p(8, HDR)];
    let passes = [
        pass(4, &compose_r, &compose_w, &[]),
        pass(1, &[], &geo_w, &[]),
        pass(3, &resolve_r, &resolve_w, &[]),
        pass(2, &trace_r, &trace_w, &[]),
    ];
    assert_eq!(
        compile(&decl, &passes, &[ResourceId(8)], v(0))
            .unwrap()
            .order,
        [PassId(1), PassId(2), PassId(3), PassId(4)]
    );
    for (index, storage) in [
        (1, Storage::Retained),
        (2, Storage::Input { backing: 12 }),
        (2, Storage::Transient),
        (3, Storage::Input { backing: 13 }),
        (4, Storage::Retained),
        (4, Storage::ExternalOutput { backing: 14 }),
        (5, Storage::NextHistory),
        (7, Storage::PreviousHistory { backing: 15 }),
    ] {
        let mut bad = decl;
        bad[index].storage = storage;
        assert_eq!(
            compile(&bad, &passes, &[ResourceId(8)], v(0)),
            Err(PlanError::InternalOnly(ResourceId(index as u16)))
        );
    }
    for i in 1..=7 {
        assert_eq!(
            compile(&decl, &passes, &[ResourceId(i)], v(0)),
            Err(PlanError::InternalOnly(ResourceId(i)))
        );
    }
    for (index, shape) in [(3, blocker), (5, temporal_diag), (7, trace_diag)] {
        let mut bad = decl;
        bad[index].shape = shape;
        if index == 3 {
            bad[index].storage = Storage::NextHistory;
        }
        assert!(
            matches!(compile(&bad,&passes,&[ResourceId(8)],v(0)),Err(PlanError::ShapeMismatch(_,id)) if id==ResourceId(index as u16))
        );
    }
    for shape in [
        Shape {
            samples: 2,
            ..signal
        },
        Shape {
            format: Format::Rgba16Float,
            ..signal
        },
        Shape {
            width: 4097,
            ..signal
        },
        Shape {
            width: 1024,
            height: 257,
            ..signal
        },
    ] {
        let mut bad = decl;
        bad[3].shape = shape;
        assert_eq!(
            compile(&bad, &passes, &[ResourceId(8)], v(0)),
            Err(PlanError::InvalidShape(ResourceId(3)))
        );
    }
}

#[test]
fn exact_material_domains_admit_only_qualified_read_roles_and_internal_targets() {
    let depth = Shape {
        format: Format::R32DepthFamily,
        domain: Domain::MaterialDeviceDepth,
        ..HDR
    };
    let normal = Shape {
        domain: Domain::MaterialWorldNormal,
        ..HDR
    };
    let class = Shape {
        domain: Domain::MaterialClassMask,
        ..HDR
    };
    let albedo = Shape {
        domain: Domain::MaterialAlbedo,
        ..HDR
    };
    let direct = Shape {
        domain: Domain::MaterialOldDirect,
        ..HDR
    };
    let ambient = Shape {
        domain: Domain::MaterialOldAmbient,
        ..HDR
    };
    let skin = Shape {
        domain: Domain::MaterialSkinProfile,
        ..HDR
    };
    let dt = Shape {
        domain: Domain::MaterialDirectTarget,
        ..HDR
    };
    let at = Shape {
        domain: Domain::MaterialAmbientTarget,
        ..HDR
    };
    let diagnostic = Shape {
        domain: Domain::MaterialDiagnostic,
        ..HDR
    };
    let decl = [
        r(0, HDR, Storage::Input { backing: 10 }),
        r(1, depth, Storage::Input { backing: 11 }),
        r(2, normal, Storage::Input { backing: 12 }),
        r(3, class, Storage::Input { backing: 13 }),
        r(4, albedo, Storage::Input { backing: 14 }),
        r(5, direct, Storage::Input { backing: 15 }),
        r(6, ambient, Storage::Input { backing: 16 }),
        r(7, skin, Storage::Input { backing: 17 }),
        r(8, HDR, Storage::Retained),
        r(9, dt, Storage::Retained),
        r(10, at, Storage::Transient),
        r(11, diagnostic, Storage::Retained),
    ];
    let reads = [
        p(0, HDR),
        p(1, depth),
        p(2, normal),
        p(3, class),
        p(4, albedo),
        p(5, direct),
        p(6, ambient),
        p(7, skin),
    ];
    let writes = [p(8, HDR), p(9, dt), p(10, at), p(11, diagnostic)];
    let passes = [pass(1, &reads, &writes, &[])];
    assert_eq!(
        compile(&decl, &passes, &[ResourceId(8)], v(0))
            .unwrap()
            .order,
        [PassId(1)]
    );
    for i in 1..=7 {
        let mut bad = decl;
        bad[i].storage = Storage::NextHistory;
        assert_eq!(
            compile(&bad, &passes, &[ResourceId(8)], v(0)),
            Err(PlanError::InternalOnly(ResourceId(i as u16)))
        );
    }
    for i in 9..=11 {
        let mut bad = decl;
        bad[i].storage = Storage::ExternalOutput { backing: 30 };
        assert_eq!(
            compile(&bad, &passes, &[ResourceId(8)], v(0)),
            Err(PlanError::InternalOnly(ResourceId(i as u16)))
        );
    }
    for i in [1, 2, 3, 4, 5, 6, 7, 9, 10, 11] {
        assert_eq!(
            compile(&decl, &passes, &[ResourceId(i)], v(0)),
            Err(PlanError::InternalOnly(ResourceId(i)))
        );
    }
    for (i, shape) in [
        (
            1,
            Shape {
                format: Format::Rgba32Float,
                ..depth
            },
        ),
        (
            4,
            Shape {
                format: Format::Rgba16Float,
                ..albedo
            },
        ),
        (9, Shape { samples: 2, ..dt }),
        (10, Shape { width: 4097, ..at }),
        (
            11,
            Shape {
                width: 1024,
                height: 257,
                ..diagnostic
            },
        ),
    ] {
        let mut bad = decl;
        bad[i].shape = shape;
        assert_eq!(
            compile(&bad, &passes, &[ResourceId(8)], v(0)),
            Err(PlanError::InvalidShape(ResourceId(i as u16)))
        );
    }
    let mut bad = decl;
    bad[5].shape = ambient;
    assert!(matches!(
        compile(&bad, &passes, &[ResourceId(8)], v(0)),
        Err(PlanError::ShapeMismatch(_, ResourceId(5)))
    ));
}

#[test]
fn exact_cloud_temporal_domains_preserve_current_rays_and_paired_radiance_geometry() {
    let ray = Shape {
        domain: Domain::CloudRayDepth,
        ..HDR
    };
    let march = Shape {
        domain: Domain::CloudMarchColor,
        ..HDR
    };
    let scatter = Shape {
        domain: Domain::CloudScatterT,
        ..HDR
    };
    let geom = Shape {
        domain: Domain::CloudGeometry,
        ..HDR
    };
    let diag = Shape {
        domain: Domain::CloudTemporalDiagnostic,
        ..HDR
    };
    let decl = [
        r(0, HDR, Storage::Input { backing: 10 }),
        r(1, ray, Storage::Input { backing: 11 }),
        r(2, march, Storage::Retained),
        r(3, scatter, Storage::Transient),
        r(4, geom, Storage::NextHistory),
        r(5, HDR, Storage::Retained),
        r(6, scatter, Storage::NextHistory),
        r(7, diag, Storage::Retained),
    ];
    let march_r = [p(0, HDR), p(1, ray)];
    let march_w = [p(2, march), p(3, scatter), p(4, geom)];
    let resolve_r = [p(0, HDR), p(1, ray), p(3, scatter), p(4, geom)];
    let resolve_w = [p(5, HDR), p(6, scatter), p(7, diag)];
    let passes = [
        pass(2, &resolve_r, &resolve_w, &[]),
        pass(1, &march_r, &march_w, &[]),
    ];
    assert_eq!(
        compile(&decl, &passes, &[ResourceId(5)], v(0))
            .unwrap()
            .order,
        [PassId(1), PassId(2)]
    );
    for (i, storage) in [
        (1, Storage::Retained),
        (2, Storage::NextHistory),
        (3, Storage::Input { backing: 12 }),
        (4, Storage::Retained),
        (4, Storage::Transient),
        (6, Storage::ExternalOutput { backing: 13 }),
        (7, Storage::PreviousHistory { backing: 14 }),
    ] {
        let mut bad = decl;
        bad[i].storage = storage;
        assert_eq!(
            compile(&bad, &passes, &[ResourceId(5)], v(0)),
            Err(PlanError::InternalOnly(ResourceId(i as u16)))
        );
    }
    for i in [1, 2, 3, 4, 6, 7] {
        assert_eq!(
            compile(&decl, &passes, &[ResourceId(i)], v(0)),
            Err(PlanError::InternalOnly(ResourceId(i)))
        );
    }
    for shape in [
        Shape {
            samples: 2,
            ..scatter
        },
        Shape {
            format: Format::Rgba16Float,
            ..scatter
        },
        Shape {
            width: 4097,
            ..scatter
        },
        Shape {
            width: 1024,
            height: 257,
            ..scatter
        },
    ] {
        let mut bad = decl;
        bad[3].shape = shape;
        assert_eq!(
            compile(&bad, &passes, &[ResourceId(5)], v(0)),
            Err(PlanError::InvalidShape(ResourceId(3)))
        );
    }
    let mut bad = decl;
    bad[4].shape = scatter;
    assert!(matches!(
        compile(&bad, &passes, &[ResourceId(5)], v(0)),
        Err(PlanError::ShapeMismatch(_, ResourceId(4)))
    ));
}

#[test]
fn exact_g01_pre_hud_and_current_hud_are_separate_native_display_roles() {
    let pre = Shape {
        domain: Domain::G01SceneDisplay,
        ..SDR
    };
    let hud = Shape {
        domain: Domain::G01HudDisplay,
        ..SDR
    };
    let decl = [
        r(0, HDR, Storage::Input { backing: 1 }),
        r(1, pre, Storage::Retained),
        r(2, hud, Storage::Input { backing: 2 }),
        r(3, SDR, Storage::Retained),
    ];
    let preview_reads = [p(0, HDR)];
    let preview_writes = [p(1, pre)];
    let hud_reads = [p(1, pre), p(2, hud)];
    let hud_writes = [p(3, SDR)];
    let passes = [
        pass(2, &hud_reads, &hud_writes, &[]),
        pass(1, &preview_reads, &preview_writes, &[]),
    ];
    // CPU connects exact roles and ordered lifetimes; native recipe admission
    // additionally qualifies actual histogram/resolve/source and dedicated writers.
    assert_eq!(
        compile(&decl, &passes, &[ResourceId(3), ResourceId(1)], v(0))
            .unwrap()
            .order,
        [PassId(1), PassId(2)]
    );
    for (i, storage) in [
        (1, Storage::Input { backing: 3 }),
        (1, Storage::NextHistory),
        (1, Storage::ExternalOutput { backing: 4 }),
        (2, Storage::Retained),
        (2, Storage::PreviousHistory { backing: 5 }),
        (2, Storage::NextHistory),
    ] {
        let mut bad = decl;
        bad[i].storage = storage;
        assert_eq!(
            compile(&bad, &passes, &[ResourceId(3)], v(0)),
            Err(PlanError::InternalOnly(ResourceId(i as u16)))
        );
    }
    assert_eq!(
        compile(&decl, &passes, &[ResourceId(2)], v(0)),
        Err(PlanError::InternalOnly(ResourceId(2)))
    );
    for shape in [
        Shape { samples: 2, ..hud },
        Shape {
            format: Format::Rgba32Float,
            ..hud
        },
        Shape { width: 4097, ..hud },
    ] {
        let mut bad = decl;
        bad[2].shape = shape;
        assert_eq!(
            compile(&bad, &passes, &[ResourceId(3)], v(0)),
            Err(PlanError::InvalidShape(ResourceId(2)))
        );
    }
}
