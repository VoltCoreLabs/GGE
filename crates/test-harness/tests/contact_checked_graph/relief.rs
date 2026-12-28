//! Sequential actual native material chart relief in existing G06 fixture.
//! Explicit owned raster, true D32 and authored opaque columns, no game input.
use super::*;
use gge_shader_pack::{
    Layout, ao, contact_relief, offline_manifest, verify_contact_relief_owned_bundle,
};
use std::io::Write;
const ATLAS: [u32; 2] = [128, 128];
const GEO: PassId = PassId(10);
const RELIEF: PassId = PassId(20);
fn geometry(d: &ID3D11Device) -> ID3D11PixelShader {
    let bytes = compile_native(
        include_str!("relief_geometry.hlsl"),
        s!("PSOwnedReliefGeometry"),
        s!("ps_5_0"),
    );
    let (r, desc) = reflection(&bytes);
    assert_eq!(
        (
            desc.Version,
            desc.BoundResources,
            desc.ConstantBuffers,
            desc.OutputParameters
        ),
        (0x50, 1, 1, 5)
    );
    let (mut mask, mut depth) = (0u32, false);
    for i in 0..desc.OutputParameters {
        let mut o = D3D11_SIGNATURE_PARAMETER_DESC::default();
        unsafe { r.GetOutputParameterDesc(i, &mut o).unwrap() };
        match o.SystemValueType {
            D3D_NAME_TARGET => {
                assert!(o.SemanticIndex < 4 && o.Mask == 15);
                mask |= 1 << o.SemanticIndex;
            }
            D3D_NAME_DEPTH => {
                assert!(!depth && o.Mask == 1);
                depth = true;
            }
            _ => panic!("actual relief geometry output"),
        }
    }
    assert_eq!((mask, depth), (15, true));
    let mut ps = None;
    unsafe {
        d.CreatePixelShader(&bytes, None::<&ID3D11ClassLinkage>, Some(&mut ps))
            .unwrap()
    };
    ps.unwrap()
}
fn relief_shader(d: &ID3D11Device) -> ID3D11ComputeShader {
    let source = include_str!("../../../../shaders/contact/contact_relief_cs.hlsl");
    let bytes = compile_native(
        &source.replacen("#include \"contact_common.hlsli\"", COMMON, 1),
        s!("CSContactRelief"),
        s!("cs_5_0"),
    );
    let layout = Layout::ContactReliefOwnedLab;
    let [spec] = layout.specs() else {
        panic!("one exact program")
    };
    // Existing accepted exclusive native fixture bundle pattern. Only the
    // two exact owned fresh files are cleaned, never recursive deletion.
    struct Bundle(std::path::PathBuf, &'static str);
    impl Drop for Bundle {
        fn drop(&mut self) {
            for name in [self.1, "manifest.json"] {
                let _ = std::fs::remove_file(self.0.join(name));
            }
            let _ = std::fs::remove_dir(&self.0);
        }
    }
    let path = std::env::temp_dir().join(format!(
        "gge-contact-relief-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&path).unwrap();
    let bundle = Bundle(path, spec.file);
    std::fs::File::create_new(bundle.0.join(spec.file))
        .unwrap()
        .write_all(&bytes)
        .unwrap();
    let manifest = offline_manifest(&bundle.0, layout).unwrap();
    std::fs::File::create_new(bundle.0.join("manifest.json"))
        .unwrap()
        .write_all(&manifest)
        .unwrap();
    let checked = verify_contact_relief_owned_bundle(&bundle.0).unwrap();
    assert_eq!(&*checked, bytes);
    compute_bytes(
        d,
        &checked,
        &[
            "LinearBase",
            "OwnedDirect",
            "DeviceDepth",
            "WorldNormal",
            "ReceiverMask",
            "WorldTangent",
            "ChartCoordinate",
            "HeightAtlas",
        ],
        &["Composite", "ReliefDiagnostic"],
        Some(80),
    )
}
fn atlas(d: &ID3D11Device, values: &[[f32; 4]]) -> Input {
    assert_eq!(values.len(), (ATLAS[0] * ATLAS[1]) as usize);
    let mut texture = None;
    unsafe {
        d.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Width: ATLAS[0],
                Height: ATLAS[1],
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                ..Default::default()
            },
            Some(&D3D11_SUBRESOURCE_DATA {
                pSysMem: values.as_ptr().cast(),
                SysMemPitch: ATLAS[0] * 16,
                SysMemSlicePitch: 0,
            }),
            Some(&mut texture),
        )
        .unwrap()
    };
    let texture = texture.unwrap();
    let mut srv = None;
    unsafe {
        d.CreateShaderResourceView(&texture, None, Some(&mut srv))
            .unwrap()
    };
    Input {
        texture,
        srv: srv.unwrap(),
    }
}
fn verify_atlas(
    d: &ID3D11Device,
    c: &ID3D11DeviceContext,
    t: &ID3D11Texture2D,
    values: &[[f32; 4]],
) {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { t.GetDesc(&mut desc) };
    assert_eq!([desc.Width, desc.Height], ATLAS);
    desc.BindFlags = 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
    let mut stage = None;
    unsafe { d.CreateTexture2D(&desc, None, Some(&mut stage)).unwrap() };
    let stage = stage.unwrap();
    unsafe {
        c.CopyResource(&stage, t);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        c.Map(&stage, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
        let stride = ATLAS[0] as usize * 16;
        assert!(!m.pData.is_null() && m.RowPitch as usize >= stride);
        for y in 0..ATLAS[1] as usize {
            let actual = std::slice::from_raw_parts(
                m.pData.cast::<u8>().add(y * m.RowPitch as usize),
                stride,
            );
            let want = std::slice::from_raw_parts(
                values.as_ptr().add(y * ATLAS[0] as usize).cast::<u8>(),
                stride,
            );
            assert_eq!(actual, want);
        }
        c.Unmap(&stage, 0);
    }
}
fn shape_for(domain: Domain) -> Shape {
    Shape {
        domain,
        format: if domain == Domain::ContactReliefDepth {
            Format::R32DepthFamily
        } else {
            Format::Rgba32Float
        },
        width: if domain == Domain::ContactReliefAtlas {
            ATLAS[0]
        } else {
            W
        },
        height: if domain == Domain::ContactReliefAtlas {
            ATLAS[1]
        } else {
            H
        },
        samples: 1,
    }
}
fn route(id: PlanId) -> CheckedExecutionPlan {
    let resources = [
        Domain::SceneLinearRec709,
        Domain::ContactReliefDirect,
        Domain::ContactReliefAtlas,
        Domain::ContactReliefNormal,
        Domain::ContactReliefReceiver,
        Domain::ContactReliefTangent,
        Domain::ContactReliefCoordinate,
        Domain::ContactReliefDepth,
        Domain::SceneLinearRec709,
        Domain::ContactReliefDiagnostic,
    ]
    .map(shape_for)
    .into_iter()
    .enumerate()
    .map(|(i, shape)| Resource {
        id: ResourceId(i as u16),
        shape,
        storage: if i < 3 {
            Storage::Input {
                backing: 100 + i as u64,
            }
        } else {
            Storage::Retained
        },
    })
    .collect::<Vec<_>>();
    let ports = resources
        .iter()
        .map(|r| Port {
            id: r.id,
            expected: r.shape,
        })
        .collect::<Vec<_>>();
    let reads = [
        ports[0], ports[1], ports[7], ports[3], ports[4], ports[5], ports[6], ports[2],
    ];
    let on = Variant::new(COLD.0).unwrap();
    let variant = if id == OFF {
        Variant::new(OFF.0).unwrap()
    } else {
        on
    };
    let passes = [
        Pass {
            id: GEO,
            name: "actual native authored material chart geometry",
            reads: &[],
            writes: &ports[3..8],
            after: &[],
            variants: Variants::only(on),
        },
        Pass {
            id: RELIEF,
            name: "current explicit material heightfield micro-shadow",
            reads: &reads,
            writes: &ports[8..],
            after: &[],
            variants: Variants::only(on),
        },
    ];
    let export = [if id == OFF {
        ResourceId(0)
    } else {
        ResourceId(8)
    }];
    let compiled = compile(&resources, &passes, &export, variant).unwrap();
    CheckedExecutionPlan::new(
        id,
        if id == OFF {
            Mode::Bypass {
                original: ResourceId(0),
            }
        } else {
            Mode::Execute
        },
        PlanSpec {
            resources: &resources,
            passes: &passes,
            exports: &export,
            history: &[],
            variant,
        },
        &compiled,
    )
    .unwrap()
}
fn rows<'a>(
    plan: &CheckedExecutionPlan,
    epoch: GraphEpoch,
    submission: u64,
    inputs: [&'a Input; 3],
    ts: [Ticket; 7],
) -> Vec<NativeBinding<'a>> {
    plan.resources()
        .iter()
        .map(|p| {
            let id = p.resource.id.0;
            if id < 3 {
                let input = inputs[usize::from(id)];
                NativeBinding {
                    id: ResourceId(id),
                    declared_backing: Some(100 + u64::from(id)),
                    source: Source::Input {
                        texture: &input.texture,
                        srv: &input.srv,
                        producer_epoch: epoch,
                        producer_submission: submission,
                    },
                }
            } else {
                NativeBinding {
                    id: ResourceId(id),
                    declared_backing: None,
                    source: Source::Arena {
                        ticket: ts[usize::from(id - 3)],
                    },
                }
            }
        })
        .collect()
}
fn frame(epoch: GraphEpoch, submission: u64) -> ao::Frame {
    ao::Frame {
        stamp: ao::Stamp {
            generation: NonZeroU64::new(epoch.resource_generation).unwrap(),
            frame: NonZeroU64::new(submission).unwrap(),
            submission: NonZeroU64::new(submission).unwrap(),
        },
        extent: [W, H],
        space: ao::Space::OwnedForwardPerspectiveFixedAxes,
        origin: [0.; 3],
        clock_ns: submission * 16_666_667,
        camera_cut: false,
        projection: ao::Projection {
            near: NEAR,
            far: FAR,
            tan_half_fov: TAN,
        },
        settings: ao::Settings {
            radius_m: 1.,
            angular_bias: 0.,
            strength: 1.,
            quality: ao::Quality::Low,
        },
    }
}
#[inline(never)]
pub(super) fn run(d: &ID3D11Device, c: &ID3D11DeviceContext, original: &[PassRecipe<'_>]) {
    let PassRecipe::ContactGeometry(geo) = original[0] else {
        panic!()
    };
    let pixel = geometry(d);
    let shader = relief_shader(d);
    update(c, geo.pixel_constants[0].as_ref().unwrap(), &[W, H, 0, 0]);
    // New actual current unshadowed source for this one explicitly known
    // directional light and material relief. Other light stays in residual.
    let mut base_pixels: Vec<[f32; 4]> = (0..PIXELS)
        .map(|i| [0.9 + i as f32 * 0.0001, 0.8, 0.7, 0.5])
        .collect();
    let mut direct_pixels = vec![[0.4, 0.3, 0., 0.]; PIXELS];
    base_pixels[0][0] = f32::NAN;
    // These are actual qualified floor-chart hit candidates, not just
    // unrelated wall pixels: raw zero/subnormal channels on an active hit,
    // negative subnormal, overallocated direct and exact no light.
    base_pixels[601][2] = f32::from_bits(1);
    base_pixels[601][3] = f32::from_bits(0x8000_0000);
    direct_pixels[545][0] = f32::from_bits(0x8000_0001);
    direct_pixels[551][0] = 2.;
    direct_pixels[573] = [0.; 4];
    let base = input(d, &base_pixels);
    let direct = input(d, &direct_pixels);
    let mut values = Vec::new();
    for y in 0..ATLAS[1] {
        for x in 0..ATLAS[0] {
            let height = if (x + y) % 5 <= 1 { 0.6 } else { 0.1 };
            let region = 1 + x / 16 + 8 * (y / 16);
            let valid = if x.is_multiple_of(17) || y.is_multiple_of(13) {
                0.
            } else {
                1.
            };
            values.push([height, region as f32, valid, 0.]);
        }
    }
    let atlas = atlas(d, &values);
    let foreign_atlas = self::atlas(d, &values);
    verify_atlas(d, c, &atlas.texture, &values);
    let input_refs = [&base, &direct, &atlas];
    let color_desc = ResourceDesc::Texture {
        width: W,
        height: H,
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Color,
    };
    let storage = ResourceDesc::Texture {
        width: W,
        height: H,
        format: TextureFormat::Rgba32Float,
        role: TextureRole::Storage,
    };
    let depth = ResourceDesc::Depth {
        width: W,
        height: H,
        format: DepthFormat::D32Float,
    };
    let mut arena = unsafe { OwnedResources::new(d, NonZeroU64::new(1_000_000).unwrap()).unwrap() };
    let Configured::Allocated(set) = arena
        .configure(&[
            color_desc, color_desc, color_desc, color_desc, depth, storage, storage,
        ])
        .unwrap()
    else {
        panic!()
    };
    let ts = std::array::from_fn(|i| arena.ticket(set, i).unwrap());
    let epoch = GraphEpoch {
        device_owner: 1,
        device_generation: 1,
        resource_generation: set.generation(),
    };
    let controls = unsafe { ContactReliefConstants::new(c, epoch, [W, H], ATLAS).unwrap() };
    let recipes = [
        PassRecipe::ContactReliefGeometry(GraphicsRecipe {
            plan: COLD,
            pass: GEO,
            pixel: &pixel,
            ..geo
        }),
        PassRecipe::ContactRelief(ContactReliefRecipe {
            plan: COLD,
            pass: RELIEF,
            shader: &shader,
            constants: &controls,
        }),
    ];
    let plans = || vec![route(OFF), route(COLD)];
    let bad = [
        PassRecipe::ContactGeometry(GraphicsRecipe {
            plan: COLD,
            pass: GEO,
            pixel: &pixel,
            ..geo
        }),
        recipes[1],
    ];
    assert!(matches!(
        unsafe { GraphExecutor::attach_mixed(c, epoch, plans(), &bad) },
        Err(GraphError::InvalidRecipe(COLD, GEO))
    ));
    let mut graph = unsafe { GraphExecutor::attach_mixed(c, epoch, plans(), &recipes).unwrap() };
    assert!(unsafe { graph.create_profiler(&[COLD], 1) }.is_err());
    let before = state(c);
    let settings = contact_relief::Settings {
        light: [0.48, 0.6, 0.64],
        strength: 0.8,
        reach_m: 0.15,
        height_m: 0.05,
        cell_m: [0.05; 2],
        bias_m: 0.0005,
        atlas_extent: ATLAS,
    };
    let mut prior_hits = 0;
    for (submission, bias) in [(1, 0.0005), (2, 0.005)] {
        let f = frame(epoch, submission);
        let prove = |role, extent, t: &Input| contact_relief::Proven {
            stamp: f.stamp,
            role,
            view: ao::View {
                resource: NonZeroU64::new(id(&t.texture) as u64).unwrap(),
                format: ao::Format::Float4,
                extent,
                samples: 1,
                mip: 0,
                slice: 0,
            },
        };
        let evidence = contact_relief::Inputs {
            base: prove(contact_relief::Role::Base, [W, H], &base),
            direct: prove(contact_relief::Role::Direct, [W, H], &direct),
            atlas: prove(contact_relief::Role::Atlas, ATLAS, &atlas),
        };
        let current = contact_relief::Settings {
            bias_m: bias,
            ..settings
        };
        assert_eq!(
            contact_relief::select(false, f, current, None).unwrap(),
            contact_relief::Action::Original
        );
        assert_eq!(
            contact_relief::select(
                true,
                f,
                contact_relief::Settings {
                    strength: -0.,
                    ..current
                },
                None
            )
            .unwrap(),
            contact_relief::Action::Original
        );
        assert_eq!(
            contact_relief::select(
                true,
                f,
                contact_relief::Settings {
                    height_m: 0.,
                    ..current
                },
                None
            )
            .unwrap(),
            contact_relief::Action::Original
        );
        let contact_relief::Action::Active(work) =
            contact_relief::select(true, f, current, Some(evidence)).unwrap()
        else {
            panic!()
        };
        let rows = rows(graph.plan(COLD).unwrap(), epoch, submission, input_refs, ts);
        assert!(matches!(
            unsafe { graph.execute_frame(COLD, epoch, submission, Some(&arena), &rows) },
            Err(GraphError::InvalidContactReliefControls(COLD, RELIEF))
        ));
        let native = input_refs.map(|v| ContactReliefNativeInput {
            texture: &v.texture,
            srv: &v.srv,
        });
        unsafe { controls.update(c, epoch, submission, work, native).unwrap() };
        if submission == 1 {
            let mut alias = rows.clone();
            let base_source = alias.iter().find(|r| r.id == ResourceId(0)).unwrap().source;
            alias
                .iter_mut()
                .find(|r| r.id == ResourceId(1))
                .unwrap()
                .source = base_source;
            assert!(matches!(
                unsafe { graph.execute_frame(COLD, epoch, submission, Some(&arena), &alias) },
                Err(GraphError::InvalidContactReliefControls(COLD, RELIEF))
            ));
            let foreign = self::rows(
                graph.plan(COLD).unwrap(),
                epoch,
                submission,
                [&base, &direct, &foreign_atlas],
                ts,
            );
            assert!(matches!(
                unsafe { graph.execute_frame(COLD, epoch, submission, Some(&arena), &foreign) },
                Err(GraphError::InvalidContactReliefControls(COLD, RELIEF))
            ));
            assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (0, 0));
        }
        let receipt =
            unsafe { graph.execute_frame(COLD, epoch, submission, Some(&arena), &rows) }.unwrap();
        assert_eq!(
            id(receipt.exports().next().unwrap().texture()),
            id(texture(&arena, ts[5]))
        );
        let normal = four(d, c, texture(&arena, ts[0]));
        let mask = four(d, c, texture(&arena, ts[1]));
        let tangents = four(d, c, texture(&arena, ts[2]));
        let chart = four(d, c, texture(&arena, ts[3]));
        let depth = read_floats(d, c, texture(&arena, ts[4]), 1);
        let output = four(d, c, texture(&arena, ts[5]));
        let diag = four(d, c, texture(&arena, ts[6]));
        let (
            mut hit,
            mut neutral,
            mut invalid,
            mut unknown,
            mut region,
            mut outchart,
            mut backface,
        ) = (0, 0, 0, 0, 0, 0, 0);
        for i in 0..PIXELS {
            let p = contact_relief::Pixel {
                base: base_pixels[i],
                direct: direct_pixels[i],
                depth: depth[i],
                normal: normal[i],
                mask: mask[i],
                tangent: tangents[i],
                chart: chart[i],
            };
            let want =
                contact_relief::pixel(work, [i as u32 % W, i as u32 / W], p, &values).unwrap();
            close(output[i], want.color, 4e-5);
            close(diag[i], want.diagnostic, 4e-5);
            assert_eq!(diag[i][0], want.diagnostic[0] as f32);
            assert_eq!(diag[i][3], want.diagnostic[3] as f32);
            assert!(diag[i][0] >= 0. && diag[i][0] <= 16.);
            match want.stop {
                contact_relief::Stop::Hit => {
                    hit += 1;
                    assert!(output[i][0] < base_pixels[i][0] || output[i][1] < base_pixels[i][1]);
                }
                contact_relief::Stop::Invalid => invalid += 1,
                contact_relief::Stop::UnknownCell => unknown += 1,
                contact_relief::Stop::Region => region += 1,
                contact_relief::Stop::OutOfChart => outchart += 1,
                contact_relief::Stop::NoHit => neutral += 1,
            }
            if i == 0 {
                assert_eq!(output[i], [0.; 4]);
            } else {
                assert_eq!(output[i][3].to_bits(), base_pixels[i][3].to_bits());
                assert_eq!(output[i][2].to_bits(), base_pixels[i][2].to_bits());
                if want.stop != contact_relief::Stop::Hit {
                    assert_eq!(
                        output[i].map(f32::to_bits),
                        base_pixels[i].map(f32::to_bits)
                    );
                }
                if normal[i][2] == -1. && mask[i][0] == 1. && chart[i][3] == 1. {
                    backface += 1;
                    assert_eq!(diag[i][3], 0.);
                }
            }
        }
        assert!(hit > 0 && neutral > 0 && invalid > 0 && unknown > 0 && region > 0 && backface > 0);
        assert_eq!(diag[545][3], 0.);
        assert_eq!(diag[551][3], 0.);
        assert_eq!(diag[573][3], 0.);
        assert_eq!(diag[601][3], 1.);
        assert_eq!(output[601][2].to_bits(), 1);
        assert_eq!(output[601][3].to_bits(), 0x8000_0000);
        if submission == 1 {
            prior_hits = hit;
        } else {
            assert!(
                hit < prior_hits,
                "actual stronger bias excludes a real subset"
            );
        }
        assert_eq!(state(c), before);
        verify_atlas(d, c, &atlas.texture, &values);
        println!(
            "owned material relief actual native hits={hit} neutral={neutral} invalid={invalid} unknown={unknown} region={region} outchart={outchart} backface={backface}"
        );
    }
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (2, 2));
    let retained = four(d, c, texture(&arena, ts[5]));
    let off_rows = rows(graph.plan(OFF).unwrap(), epoch, 3, input_refs, ts);
    let receipt = unsafe { graph.execute_frame(OFF, epoch, 3, None, &off_rows) }.unwrap();
    assert!(receipt.logical().bypass());
    assert_eq!(
        id(receipt.exports().next().unwrap().texture()),
        id(&base.texture)
    );
    assert_eq!((graph.issued_dispatches(), graph.issued_draws()), (2, 2));
    assert_eq!(four(d, c, texture(&arena, ts[5])), retained);
    let actual_base = four(d, c, &base.texture);
    assert!(
        actual_base
            .iter()
            .zip(&base_pixels)
            .all(|(a, b)| a.map(f32::to_bits) == b.map(f32::to_bits))
    );
    let actual_direct = four(d, c, &direct.texture);
    assert!(
        actual_direct
            .iter()
            .zip(&direct_pixels)
            .all(|(a, b)| a.map(f32::to_bits) == b.map(f32::to_bits))
    );
    assert_eq!(state(c), before);
}
