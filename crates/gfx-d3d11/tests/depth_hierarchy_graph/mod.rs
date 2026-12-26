//! Shared native graph witness using existing private WARP/typed D32 and
//! staging/state helper fixture. Test-only strict SM5, no runtime compile.
use super::*;
use gge_core::frame_graph::depth_hierarchy::{DepthHierarchyLayout, DepthProjection};
use gge_gfx_d3d11::{
    graph_executor::{DepthHierarchyConstants, DepthHierarchyControlError, DepthHierarchyRecipe},
    pass_state::PassError,
};
use windows::core::PCSTR;

const PREFIX: PlanId = PlanId(2);
const ORIGINAL: ResourceId = ResourceId(0);
const SOURCE: ResourceId = ResourceId(1);
fn layout() -> DepthHierarchyLayout {
    DepthHierarchyLayout::new(EXTENT, 3).unwrap()
}
fn level_id(level: u8) -> ResourceId {
    ResourceId(1 + u16::from(level))
}
fn pass_id(level: u8) -> PassId {
    PassId(10 + u16::from(level))
}
fn plan(id: PlanId, levels: u8) -> CheckedExecutionPlan {
    let mut resources = vec![
        Resource {
            id: ORIGINAL,
            shape: shape(Domain::SceneLinearRec709),
            storage: Storage::Input { backing: 10 },
        },
        Resource {
            id: SOURCE,
            shape: Shape {
                width: W,
                height: H,
                samples: 1,
                format: Format::R32DepthFamily,
                domain: Domain::DeviceDepthLess,
            },
            storage: Storage::Input { backing: 11 },
        },
    ];
    for level in 1..=levels {
        resources.push(Resource {
            id: level_id(level),
            shape: layout().shape(level).unwrap(),
            storage: Storage::Retained,
        });
    }
    let ports: Vec<_> = resources
        .iter()
        .map(|r| Port {
            id: r.id,
            expected: r.shape,
        })
        .collect();
    let passes: Vec<_> = (1..=levels)
        .map(|level| {
            let i = usize::from(level);
            Pass {
                id: pass_id(level),
                name: "shared current metric depth range",
                reads: &ports[i..i + 1],
                writes: &ports[i + 1..i + 2],
                after: &[],
                variants: Variants::ALL,
            }
        })
        .collect();
    let variant = Variant::new(id.0).unwrap();
    let exports = [ORIGINAL]; // Internal prepasses do not export an effect/retag scene color.
    let compiled = compile(&resources, &passes, &exports, variant).unwrap();
    let mode = if levels == 0 {
        Mode::Bypass { original: ORIGINAL }
    } else {
        Mode::Execute
    };
    CheckedExecutionPlan::new(
        id,
        mode,
        PlanSpec {
            resources: &resources,
            passes: &passes,
            exports: &exports,
            history: &[],
            variant,
        },
        &compiled,
    )
    .unwrap()
}
fn shader(d: &ID3D11Device, source: &[u8], entry: PCSTR) -> ID3D11ComputeShader {
    let (mut code, mut diagnostic) = (None, None);
    if let Err(e) = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            s!("gge-exact-shared-depth.hlsl"),
            None,
            None::<&ID3DInclude>,
            entry,
            s!("cs_5_0"),
            D3DCOMPILE_ENABLE_STRICTNESS
                | D3DCOMPILE_WARNINGS_ARE_ERRORS
                | D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut diagnostic),
        )
    } {
        let detail = diagnostic.map(|b| unsafe {
            String::from_utf8_lossy(std::slice::from_raw_parts(
                b.GetBufferPointer().cast::<u8>(),
                b.GetBufferSize(),
            ))
            .into_owned()
        });
        panic!("actual strict depth FXC {e:?} {detail:?}");
    }
    let code = code.unwrap();
    let bytes = unsafe {
        std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
    };
    let mut cs = None;
    unsafe {
        d.CreateComputeShader(bytes, None::<&ID3D11ClassLinkage>, Some(&mut cs))
            .unwrap();
    }
    cs.unwrap()
}
fn view(
    arena: &OwnedResources,
    set: ResourceSet,
    level: u8,
) -> (
    &ID3D11Texture2D,
    &ID3D11ShaderResourceView,
    &ID3D11UnorderedAccessView,
) {
    let NativeView::Texture {
        texture,
        srv,
        uav: Some(uav),
        ..
    } = arena
        .view(arena.ticket(set, usize::from(level - 1)).unwrap())
        .unwrap()
        .native
    else {
        panic!("actual typed level")
    };
    (texture, srv, uav)
}
fn read_level(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    arena: &OwnedResources,
    set: ResourceSet,
    level: u8,
) -> Vec<[f32; 4]> {
    let shape = layout().shape(level).unwrap();
    read_words_extent(
        d,
        c,
        view(arena, set, level).0,
        DXGI_FORMAT_R32G32B32A32_FLOAT,
        4,
        [shape.width, shape.height],
    )
    .as_chunks::<4>()
    .0
    .iter()
    .map(|p| p.map(f32::from_bits))
    .collect()
}
fn bindings<'a>(
    plan: &CheckedExecutionPlan,
    original: &'a Input,
    depth: &'a Input,
    arena: &OwnedResources,
    set: ResourceSet,
    ep: GraphEpoch,
    submission: u64,
) -> Vec<NativeBinding<'a>> {
    plan.resources()
        .iter()
        .map(|r| {
            let id = r.resource.id;
            let (declared_backing, source) = match id {
                ORIGINAL | SOURCE => {
                    let (input, backing) = if id == ORIGINAL {
                        (original, 10)
                    } else {
                        (depth, 11)
                    };
                    (
                        Some(backing),
                        Source::Input {
                            texture: &input.texture,
                            srv: &input.srv,
                            producer_epoch: ep,
                            producer_submission: submission,
                        },
                    )
                }
                ResourceId(n) => (
                    None,
                    Source::Arena {
                        ticket: arena.ticket(set, usize::from(n - 2)).unwrap(),
                    },
                ),
            };
            NativeBinding {
                id,
                declared_backing,
                source,
            }
        })
        .collect()
}
fn verify_level(actual: &[[f32; 4]], level: u8, source: &[f32], projection: DepthProjection) {
    // Independent direct original-pixel oracle for every level, not recursive
    // reduction mirroring GPU logic. No GPU result is fed back to frame work.
    let span = 1u32 << level;
    let s = layout().shape(level).unwrap();
    assert_eq!(actual.len(), (s.width * s.height) as usize);
    let near = f64::from(projection.near());
    let far = f64::from(projection.far());
    for (i, p) in actual.iter().enumerate() {
        let (x, y) = (i as u32 % s.width * span, i as u32 / s.width * span);
        let (right, bottom) = ((x + span).min(W), (y + span).min(H));
        let mut valid = Vec::new();
        for sy in y..bottom {
            for sx in x..right {
                let z = source[(sy * W + sx) as usize];
                if z.is_finite() && (0. ..1.).contains(&z) {
                    valid.push(near * far / (far - f64::from(z) * (far - near)));
                }
            }
        }
        assert_eq!(p[2], valid.len() as f32);
        assert_eq!(p[3], ((right - x) * (bottom - y)) as f32);
        if valid.is_empty() {
            assert_eq!(p[..2], [0., 0.]);
        } else {
            close(
                p[0],
                valid.iter().copied().fold(f64::INFINITY, f64::min),
                2e-4,
            );
            close(p[1], valid.iter().copied().fold(0., f64::max), 2e-4);
        }
    }
}
#[test]
fn actual_shared_depth_chain_odd_edges_owner_prefix_off_guard() {
    let (d, c) = device();
    let seed = shader(
        &d,
        include_bytes!("../../../../shaders/common/depth_hierarchy_seed_cs.hlsl"),
        s!("CSDepthHierarchySeed"),
    );
    let reduce = shader(
        &d,
        include_bytes!("../../../../shaders/common/depth_hierarchy_reduce_cs.hlsl"),
        s!("CSDepthHierarchyReduce"),
    );
    let mut arena = unsafe {
        OwnedResources::new(&d, NonZeroU64::new(layout().logical_bytes()).unwrap()).unwrap()
    };
    let descs: Vec<_> = (1..=3)
        .map(|level| {
            let shape = layout().shape(level).unwrap();
            ResourceDesc::Texture {
                width: shape.width,
                height: shape.height,
                format: TextureFormat::Rgba32Float,
                role: TextureRole::Storage,
            }
        })
        .collect();
    let Configured::Allocated(set) = arena.configure(&descs).unwrap() else {
        panic!("actual three levels")
    };
    let ep = epoch(set.generation());
    assert_eq!(
        (1..=3)
            .map(|level| identity(view(&arena, set, level).0))
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        3
    );
    let stats = arena.stats();
    assert_eq!(
        (stats.allocations, stats.logical_bytes),
        (3, layout().logical_bytes())
    );
    let original_values = [[0.125, 0.5, 1.25, 0.625]; COUNT];
    let original = color(&d, &original_values, 0);
    let chart = [
        0.,
        0.5,
        1.,
        1.,
        1.,
        0.25,
        0.75,
        f32::NAN,
        f32::INFINITY,
        1.,
        -0.25,
        0.9,
        0.1,
        1.,
        1.,
    ];
    let source = depth(&d, &chart);
    let source_pixels = read_depth(&d, &c, &source.texture);
    for (&actual, &authored) in source_pixels.iter().zip(&chart) {
        if authored.is_nan() {
            assert!(actual.is_nan());
        } else {
            assert_eq!(actual.to_bits(), authored.to_bits());
        }
    }
    let controls = unsafe { DepthHierarchyConstants::new(&c, ep, layout()).unwrap() };
    let mut recipes = Vec::new();
    for (id, levels) in [(ON, 3), (PREFIX, 1)] {
        for level in 1..=levels {
            let recipe = DepthHierarchyRecipe {
                plan: id,
                pass: pass_id(level),
                shader: if level == 1 { &seed } else { &reduce },
                controls: &controls,
                level,
            };
            recipes.push(if level == 1 {
                PassRecipe::DepthHierarchySeed(recipe)
            } else {
                PassRecipe::DepthHierarchyReduce(recipe)
            });
        }
    }
    let mut wrong = recipes[..3].to_vec();
    wrong[1] = PassRecipe::DepthHierarchyReduce(DepthHierarchyRecipe {
        plan: ON,
        pass: pass_id(2),
        shader: &reduce,
        controls: &controls,
        level: 3,
    });
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, ep, vec![plan(ON, 3)], &wrong) },
        Err(GraphError::InvalidRecipe(..))
    ));
    let mut graph = unsafe {
        GraphExecutor::attach_mixed(
            &c,
            ep,
            vec![plan(OFF, 0), plan(ON, 3), plan(PREFIX, 1)],
            &recipes,
        )
        .unwrap()
    };
    let rival =
        unsafe { GraphExecutor::attach_mixed(&c, ep, vec![plan(ON, 3)], &recipes[..3]).unwrap() };
    let generic = PassRecipe::Compute(ComputeRecipe {
        plan: PREFIX,
        pass: pass_id(1),
        shader: &seed,
        classes: &[],
        constants: &[],
        samplers: &[],
        threads: [8, 8],
    });
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(&c, ep, vec![plan(PREFIX, 1)], &[generic]) },
        Err(GraphError::InvalidRecipe(..))
    ));
    let state = sentinel(&d, &c, &seed);
    for level in 1..=3 {
        unsafe {
            c.ClearUnorderedAccessViewFloat(view(&arena, set, level).2, &[-1.; 4]);
        }
    }
    let poison: [_; 3] = std::array::from_fn(|i| read_level(&d, &c, &arena, set, i as u8 + 1));
    let p = DepthProjection::new(NEAR, FAR).unwrap();
    let mut rows = bindings(
        graph.plan(ON).unwrap(),
        &original,
        &source,
        &arena,
        set,
        ep,
        0,
    );
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 0, Some(&arena), &rows) },
        Err(GraphError::InvalidDepthHierarchyControls(..))
    ));
    unsafe {
        graph.prepare_depth_hierarchy(ON, ep, 0, p).unwrap();
    }
    let wrong_plan_rows = bindings(
        graph.plan(PREFIX).unwrap(),
        &original,
        &source,
        &arena,
        set,
        ep,
        0,
    );
    assert!(matches!(
        unsafe { graph.execute_frame(PREFIX, ep, 0, Some(&arena), &wrong_plan_rows) },
        Err(GraphError::InvalidDepthHierarchyControls(..))
    ));
    assert_eq!(
        unsafe { rival.prepare_depth_hierarchy(ON, ep, 0, p) },
        Err(DepthHierarchyControlError::ForeignOwner)
    );
    let stale = rows.iter_mut().find(|r| r.id == SOURCE).unwrap();
    let rightful = stale.source;
    let Source::Input {
        producer_submission,
        ..
    } = &mut stale.source
    else {
        panic!()
    };
    *producer_submission = 2;
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 0, Some(&arena), &rows) },
        Err(GraphError::ForeignEpoch(SOURCE))
    ));
    rows.iter_mut().find(|r| r.id == SOURCE).unwrap().source = rightful;
    assert_eq!(graph.issued_dispatches(), 0);
    assert_eq!(snapshot(&c), state);
    for level in 1..=3 {
        assert_eq!(
            read_level(&d, &c, &arena, set, level),
            poison[usize::from(level - 1)]
        );
    }
    let receipt = unsafe { graph.execute_frame(ON, ep, 0, Some(&arena), &rows).unwrap() };
    assert!(!receipt.logical().bypass());
    assert_eq!(
        identity(receipt.exports().next().unwrap().texture()),
        identity(&original.texture)
    );
    let full: [_; 3] = std::array::from_fn(|i| read_level(&d, &c, &arena, set, i as u8 + 1));
    for (i, values) in full.iter().enumerate() {
        verify_level(values, i as u8 + 1, &source_pixels, p);
    }
    assert!(full[0].iter().any(|v| v[2] == 0.) && full[0].iter().any(|v| v[2] > 0. && v[2] < v[3]));
    assert_eq!(graph.issued_dispatches(), 3);
    assert_eq!(snapshot(&c), state);
    let off_rows = bindings(
        graph.plan(OFF).unwrap(),
        &original,
        &source,
        &arena,
        set,
        ep,
        1,
    );
    assert_eq!(
        unsafe { graph.prepare_depth_hierarchy(OFF, ep, 1, p) },
        Err(DepthHierarchyControlError::UnknownPlan)
    );
    let off = unsafe { graph.execute_frame(OFF, ep, 1, None, &off_rows).unwrap() };
    assert!(off.logical().bypass());
    let export = off.exports().next().unwrap();
    assert_eq!(identity(export.texture()), identity(&original.texture));
    exact(&read_color(&d, &c, export.texture()), &original_values);
    let p2 = DepthProjection::new(0.5, FAR).unwrap();
    let prefix_rows = bindings(
        graph.plan(PREFIX).unwrap(),
        &original,
        &source,
        &arena,
        set,
        ep,
        2,
    );
    unsafe {
        graph.prepare_depth_hierarchy(PREFIX, ep, 2, p2).unwrap();
        graph
            .execute_frame(PREFIX, ep, 2, Some(&arena), &prefix_rows)
            .unwrap();
    }
    let half = read_level(&d, &c, &arena, set, 1);
    verify_level(&half, 1, &source_pixels, p2);
    assert_ne!(half, full[0]);
    for level in 2..=3 {
        assert_eq!(
            read_level(&d, &c, &arena, set, level),
            full[usize::from(level - 1)]
        );
    }
    assert_eq!(graph.issued_dispatches(), 4);
    assert_eq!(snapshot(&c), state);
    let rows = bindings(
        graph.plan(ON).unwrap(),
        &original,
        &source,
        &arena,
        set,
        ep,
        3,
    );
    unsafe {
        graph.prepare_depth_hierarchy(ON, ep, 3, p).unwrap();
        c.PSSetShaderResources(127, Some(&[Some(view(&arena, set, 1).1.clone())]));
    }
    let mut actual = [None];
    unsafe {
        c.PSGetShaderResources(127, Some(&mut actual));
    }
    assert_eq!(
        identity(actual[0].as_ref().unwrap()),
        identity(view(&arena, set, 1).1)
    );
    assert!(matches!(
        unsafe { graph.execute_frame(ON, ep, 3, Some(&arena), &rows) },
        Err(GraphError::Guard(PassError::Aliased))
    ));
    let mut retained = [None];
    unsafe {
        c.PSGetShaderResources(127, Some(&mut retained));
    }
    assert_eq!(
        identity(retained[0].as_ref().unwrap()),
        identity(view(&arena, set, 1).1)
    );
    assert_eq!(graph.issued_dispatches(), 4);
    assert_eq!(snapshot(&c), state);
    assert_eq!(
        unsafe { graph.prepare_depth_hierarchy(ON, ep, 4, p) },
        Err(DepthHierarchyControlError::Logical(
            ExecutionError::Poisoned
        ))
    );
    // End external sentinel before staging any other optional texture reads.
    unsafe {
        c.PSSetShaderResources(127, Some(&[None]));
    }
    assert_eq!(read_level(&d, &c, &arena, set, 1), half);
    for level in 2..=3 {
        assert_eq!(
            read_level(&d, &c, &arena, set, level),
            full[usize::from(level - 1)]
        );
    }
    assert_eq!(
        read_depth(&d, &c, &source.texture)
            .iter()
            .map(|v| v.to_bits())
            .collect::<Vec<_>>(),
        source_pixels
            .iter()
            .map(|v| v.to_bits())
            .collect::<Vec<_>>()
    );
    exact(&read_color(&d, &c, &original.texture), &original_values);
    assert_eq!(arena.stats(), stats);
    unsafe {
        d.GetDeviceRemovedReason().unwrap();
    }
}
