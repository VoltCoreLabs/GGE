//! An already-owned renderer supplies its current encoded color and consumes
//! the selected frame. Actual hidden swapchain; no game or display claim.
use super::*;
use gge_gfx_d3d11::{
    device_session::DeviceSession,
    graph_executor::GraphError,
    host_events::Subject,
    owned_color_bridge::{
        BridgeError, Choice, ColorFrame, ColorMeaning, FrameError, LdrGain, LdrGainSetup,
        OwnedColorBridge, Setup,
        presentation::{
            HostOfferV1, PresentationChoice, PresentationError, PresentationFrame,
            PresentationFrameError, PresentationRoute, PresentationSetup,
        },
    },
};
use std::io::Write;
use windows::{Win32::Foundation::DXGI_STATUS_OCCLUDED, core::HRESULT};

struct HostColor {
    texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    rtv: ID3D11RenderTargetView,
}
fn source(device: &ID3D11Device, [width, height]: [u32; 2]) -> HostColor {
    let (mut texture, mut srv, mut rtv) = (None, None, None);
    unsafe {
        device
            .CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: width,
                    Height: height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                    ..Default::default()
                },
                None,
                Some(&mut texture),
            )
            .unwrap();
        let texture = texture.unwrap();
        device
            .CreateShaderResourceView(&texture, None, Some(&mut srv))
            .unwrap();
        device
            .CreateRenderTargetView(&texture, None, Some(&mut rtv))
            .unwrap();
        HostColor {
            texture,
            srv: srv.unwrap(),
            rtv: rtv.unwrap(),
        }
    }
}
fn frame(
    source: &HostColor,
    token: gge_gfx_d3d11::owned_color_bridge::ColorGenerationToken,
    serial: u64,
) -> ColorFrame<'_> {
    ColorFrame {
        generation: token,
        submission: NonZeroU64::new(serial).unwrap(),
        subject: Subject::OwnedSyntheticHost,
        meaning: ColorMeaning::OwnedFinalDisplayEncodedSrgb,
        texture: &source.texture,
        srv: &source.srv,
    }
}
fn present(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    chain: &IDXGISwapChain1,
    selected: &ID3D11Texture2D,
    extent: [u32; 2],
    color: [u8; 4],
) -> HRESULT {
    copy_to_backbuffer(device, context, chain, selected, extent, color);
    owner_present(context, chain)
}
fn owner_present(context: &ID3D11DeviceContext, chain: &IDXGISwapChain1) -> HRESULT {
    // The host (not the bridge) owns this actual submission. A hidden
    // occlusion status is not a displayed frame or a performance result.
    let result = unsafe {
        context.Flush();
        chain.Present(0, DXGI_PRESENT(0))
    };
    assert!(
        matches!(result, S_OK | DXGI_STATUS_OCCLUDED),
        "actual owned Present returned {result:?}"
    );
    result
}

#[test]
fn actual_owned_borrowed_final_color_identity_bridge_and_generation_retirement() {
    gge_shader_pack::verify_fullscreen_slices(
        include_bytes!("../../../../shaders/post/reference-sm5/manifest.json"),
        VS,
        include_bytes!("../../../../shaders/post/reference-sm5/copy_ps.dxbc"),
    )
    .unwrap();
    let subject = Subject::OwnedSyntheticHost;
    assert!(matches!(
        OwnedColorBridge::new(Subject::Unverified),
        Err(BridgeError::UnverifiedSource)
    ));
    let mut bridge = OwnedColorBridge::new(subject).unwrap();
    // Two independently owned actual host devices; the bridge creates neither.
    let mut host = DeviceSession::new().unwrap();
    let mut foreign = DeviceSession::new().unwrap();
    let host_epoch = host
        .start_with(Driver::Warp, |_, _| Ok::<_, ()>(()))
        .unwrap();
    let foreign_epoch = foreign
        .start_with(Driver::Warp, |_, _| Ok::<_, ()>(()))
        .unwrap();
    let extent = [4, 3];
    let color = [43, 127, 201, 87];
    let mut present_statuses = Vec::new();
    foreign
        .with_current(foreign_epoch, |_, foreign_device, _| {
            let foreign_color = source(foreign_device, extent);
            host.with_current(host_epoch, |_, device, context| {
                let window = Window::new();
                let chain = swapchain(device, window.0, layout(extent[0], extent[1]));
                let original = source(device, extent);
                unsafe {
                    context
                        .ClearRenderTargetView(&original.rtv, &color.map(|c| f32::from(c) / 255.));
                }
                let before = set_sentinel(device, context);
                assert!(matches!(
                    unsafe {
                        bridge.with_generation(
                            subject,
                            foreign_device,
                            context,
                            extent,
                            Setup::OriginalOnly,
                            |_| panic!("foreign setup callback"),
                        )
                    },
                    Err(BridgeError::ForeignDevice)
                ));
                assert_eq!(snapshot(context), before);
                let first = unsafe {
                    bridge.with_generation(
                        subject,
                        device,
                        context,
                        extent,
                        Setup::EnableReferenceCopy,
                        |generation| {
                            let token = generation.token();
                            let stats = generation.private_stats().unwrap();
                            assert_eq!((stats.allocations, stats.logical_bytes), (1, 48));
                            let status = generation
                                .submit(frame(&original, token, 1), Choice::Off, |receipt| {
                                    assert!(receipt.logical().bypass());
                                    let selected = receipt.exports().next().unwrap();
                                    assert_eq!(
                                        identity(selected.texture()),
                                        identity(&original.texture)
                                    );
                                    assert_eq!(snapshot(context), before);
                                    Ok::<_, ()>(present(
                                        device,
                                        context,
                                        &chain,
                                        selected.texture(),
                                        extent,
                                        color,
                                    ))
                                })
                                .unwrap();
                            present_statuses.push(status);
                            assert_eq!(generation.issued_draws(), 0);
                            assert!(matches!(
                                generation.submit(
                                    frame(&original, token, 1),
                                    Choice::ReferenceCopy,
                                    |_| panic!("replayed frame callback")
                                ),
                                Err::<(), _>(FrameError::<()>::UseOriginal(
                                    BridgeError::OlderFrame
                                ))
                            ));
                            assert_eq!(snapshot(context), before);
                            let mut wrong_original = None;
                            let status = generation
                                .submit(
                                    frame(&original, token, 2),
                                    Choice::ReferenceCopy,
                                    |receipt| {
                                        assert!(!receipt.logical().bypass());
                                        let selected = receipt.exports().next().unwrap();
                                        assert_ne!(
                                            identity(selected.texture()),
                                            identity(&original.texture)
                                        );
                                        // Deliberately retain a test-only identity witness, never
                                        // accepted as a later original. No alias mutation or use
                                        // during draw; malformed-input rejection below.
                                        wrong_original = Some((
                                            selected.texture().clone(),
                                            selected.srv().clone(),
                                        ));
                                        assert_eq!(snapshot(context), before);
                                        Ok::<_, ()>(present(
                                            device,
                                            context,
                                            &chain,
                                            selected.texture(),
                                            extent,
                                            color,
                                        ))
                                    },
                                )
                                .unwrap();
                            present_statuses.push(status);
                            assert_eq!(
                                (generation.issued_draws(), generation.issued_dispatches()),
                                (1, 0)
                            );
                            pixels(device, context, &original.texture, color);
                            assert_eq!(snapshot(context), before);
                            // Same-generation master OFF immediately after the
                            // real private identity draw: no optional work and
                            // exact current original, not the prior copied target.
                            let status = generation
                                .submit(frame(&original, token, 3), Choice::Off, |receipt| {
                                    assert!(receipt.logical().bypass());
                                    assert_eq!(receipt.logical().submission(), 3);
                                    let selected = receipt.exports().next().unwrap();
                                    assert_eq!(
                                        identity(selected.texture()),
                                        identity(&original.texture)
                                    );
                                    assert_eq!(snapshot(context), before);
                                    Ok::<_, ()>(present(
                                        device,
                                        context,
                                        &chain,
                                        selected.texture(),
                                        extent,
                                        color,
                                    ))
                                })
                                .unwrap();
                            present_statuses.push(status);
                            assert_eq!(
                                (generation.issued_draws(), generation.issued_dispatches()),
                                (1, 0)
                            );
                            pixels(device, context, &original.texture, color);
                            assert_eq!(snapshot(context), before);
                            let (alias_texture, alias_srv) = wrong_original.unwrap();
                            let alias = ColorFrame {
                                texture: &alias_texture,
                                srv: &alias_srv,
                                ..frame(&original, token, 4)
                            };
                            assert!(matches!(
                                generation.submit(alias, Choice::Off, |_| panic!(
                                    "aliased original callback"
                                )),
                                Err::<(), _>(FrameError::<()>::UseOriginal(
                                    BridgeError::PrivateInputAlias
                                ))
                            ));
                            assert!(generation.is_retired());
                            assert_eq!(
                                (generation.issued_draws(), generation.issued_dispatches()),
                                (1, 0)
                            );
                            assert_eq!(snapshot(context), before);
                            drop((alias_texture, alias_srv));
                            token
                        },
                    )
                }
                .unwrap();
                assert!(first.rejected_or_faulted);
                let retired = first.retired_arena.unwrap();
                assert_eq!(
                    (
                        retired.allocations,
                        retired.native_refs,
                        retired.logical_bytes
                    ),
                    (0, 0, 0)
                );
                assert_eq!(snapshot(context), before);
                // The producer and real swapchain remain owned by the caller.
                // No bridge COM loan remains while the owner recreates buffers,
                // even at the exact same extent.
                unsafe {
                    chain
                        .ResizeBuffers(
                            0,
                            extent[0],
                            extent[1],
                            DXGI_FORMAT_UNKNOWN,
                            DXGI_SWAP_CHAIN_FLAG(0),
                        )
                        .unwrap();
                }
                let before = snapshot(context);
                assert!(matches!(
                    unsafe {
                        bridge.with_generation(
                            subject,
                            device,
                            context,
                            [0, 0],
                            Setup::EnableReferenceCopy,
                            |_| panic!("zero layout callback"),
                        )
                    },
                    Err(BridgeError::Suspended)
                ));
                let second = unsafe {
                    bridge.with_generation(
                        subject,
                        device,
                        context,
                        extent,
                        Setup::OriginalOnly,
                        |generation| {
                            let token = generation.token();
                            assert!(token.generation() > first.token.generation());
                            assert_eq!(generation.private_stats(), None);
                            assert!(matches!(
                                generation.submit(
                                    frame(&original, first.value, 1),
                                    Choice::Off,
                                    |_| panic!("stale generation callback")
                                ),
                                Err::<(), _>(FrameError::<()>::UseOriginal(
                                    BridgeError::StaleGeneration
                                ))
                            ));
                            assert!(matches!(
                                generation.submit(
                                    frame(&original, token, 1),
                                    Choice::ReferenceCopy,
                                    |_| panic!("unavailable copy callback")
                                ),
                                Err::<(), _>(FrameError::<()>::UseOriginal(
                                    BridgeError::CopyUnavailable
                                ))
                            ));
                            let status = generation
                                .submit(frame(&original, token, 1), Choice::Off, |receipt| {
                                    let selected = receipt.exports().next().unwrap();
                                    assert_eq!(
                                        identity(selected.texture()),
                                        identity(&original.texture)
                                    );
                                    assert_eq!(snapshot(context), before);
                                    Ok::<_, ()>(present(
                                        device,
                                        context,
                                        &chain,
                                        selected.texture(),
                                        extent,
                                        color,
                                    ))
                                })
                                .unwrap();
                            present_statuses.push(status);
                            assert!(matches!(
                                generation.submit(
                                    frame(&foreign_color, token, 2),
                                    Choice::Off,
                                    |_| panic!("foreign input callback")
                                ),
                                Err::<(), _>(FrameError::<()>::UseOriginal(BridgeError::Graph(
                                    GraphError::ForeignDevice(_)
                                )))
                            ));
                            assert_eq!(
                                (generation.issued_draws(), generation.issued_dispatches()),
                                (0, 0)
                            );
                            assert_eq!(snapshot(context), before);
                        },
                    )
                }
                .unwrap();
                assert!(second.rejected_or_faulted && second.retired_arena.is_none());
                let third = unsafe {
                    bridge.with_generation(
                        subject,
                        device,
                        context,
                        extent,
                        Setup::EnableReferenceCopy,
                        |generation| {
                            let token = generation.token();
                            // Real guarded draw and exact private pixels, but the owner
                            // declines its subsequent submission. Original remains safe.
                            assert!(matches!(
                                generation.submit(
                                    frame(&original, token, 1),
                                    Choice::ReferenceCopy,
                                    |receipt| {
                                        let selected = receipt.exports().next().unwrap();
                                        pixels(device, context, selected.texture(), color);
                                        Err::<(), _>("owner declined")
                                    }
                                ),
                                Err(FrameError::ConsumerFailed {
                                    error: "owner declined",
                                    device_error: None
                                })
                            ));
                            assert!(matches!(
                                generation.submit(
                                    frame(&original, token, 2),
                                    Choice::Off,
                                    |_| panic!("retired generation callback")
                                ),
                                Err::<(), _>(FrameError::<()>::UseOriginal(BridgeError::Retired))
                            ));
                            assert_eq!(
                                (generation.issued_draws(), generation.issued_dispatches()),
                                (1, 0)
                            );
                            pixels(device, context, &original.texture, color);
                            assert_eq!(snapshot(context), before);
                        },
                    )
                }
                .unwrap();
                assert!(third.rejected_or_faulted);
                assert_eq!(third.retired_arena.unwrap().native_refs, 0);
                let unknown = unsafe {
                    bridge.with_generation(
                        subject,
                        device,
                        context,
                        extent,
                        Setup::OriginalOnly,
                        |generation| {
                            let unverified = ColorFrame {
                                meaning: ColorMeaning::Unverified,
                                ..frame(&original, generation.token(), 1)
                            };
                            assert!(matches!(
                                generation.submit(unverified, Choice::Off, |_| panic!(
                                    "unverified source callback"
                                )),
                                Err::<(), _>(FrameError::<()>::UseOriginal(
                                    BridgeError::UnverifiedSource
                                ))
                            ));
                            assert_eq!(generation.issued_draws(), 0);
                        },
                    )
                }
                .unwrap();
                assert!(unknown.rejected_or_faulted);
                gain_witness(
                    &mut bridge,
                    device,
                    context,
                    &chain,
                    &foreign_color,
                    &before,
                );
                bridge.shutdown();
                assert!(matches!(
                    unsafe {
                        bridge.with_generation(
                            subject,
                            device,
                            context,
                            extent,
                            Setup::OriginalOnly,
                            |_| panic!("shutdown callback"),
                        )
                    },
                    Err(BridgeError::ShutDown)
                ));
                assert_eq!(snapshot(context), before);
                assert_eq!(present_statuses.len(), 4);
            })
            .unwrap();
        })
        .unwrap();
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout,"OWNED_BORROWED_COLOR_OK owner_present_statuses={:?} accepted_off=3 reference_copies=1 declined_reference=1 same_size_resize=1 applied_effects=0 game=0",present_statuses.iter().map(|hr|hr.0).collect::<Vec<_>>()).unwrap();
    stdout.flush().unwrap();
}

// One additional owned color operation in the existing actual host scenario.
// Test-only strict compiler; the runtime bridge receives only a verified
// offline fixed layout and checks the actual native reflection itself.
fn gain_program(bytes: &[u8]) -> gge_shader_pack::VerifiedLdrGainProgram {
    use gge_shader_pack::{Layout, offline_manifest, verify_ldr_gain_owned_bundle};
    struct Bundle(std::path::PathBuf, &'static str);
    impl Drop for Bundle {
        fn drop(&mut self) {
            for name in [self.1, "manifest.json"] {
                let _ = std::fs::remove_file(self.0.join(name));
            }
            let _ = std::fs::remove_dir(&self.0);
        }
    }
    let [spec] = Layout::LdrGainOwnedLab.specs() else {
        panic!("one fixed PS")
    };
    let path = std::env::temp_dir().join(format!(
        "gge-ldr-gain-{}-{}",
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
        .write_all(bytes)
        .unwrap();
    let manifest = offline_manifest(&bundle.0, Layout::LdrGainOwnedLab).unwrap();
    std::fs::File::create_new(bundle.0.join("manifest.json"))
        .unwrap()
        .write_all(&manifest)
        .unwrap();
    let program = verify_ldr_gain_owned_bundle(&bundle.0).unwrap();
    assert_eq!(program.pixel(), bytes);
    program
}
fn compiled_gain() -> gge_shader_pack::VerifiedLdrGainProgram {
    const HLSL: &[u8] = include_bytes!("../../../../shaders/post/owned_ldr_gain_ps.hlsl");
    let (mut code, mut diagnostic) = (None, None);
    if let Err(e) = unsafe {
        D3DCompile(
            HLSL.as_ptr().cast(),
            HLSL.len(),
            s!("gge-owned-ldr-gain.hlsl"),
            None,
            None::<&ID3DInclude>,
            s!("PSOwnedLdrGain"),
            s!("ps_5_0"),
            D3DCOMPILE_ENABLE_STRICTNESS
                | D3DCOMPILE_OPTIMIZATION_LEVEL3
                | D3DCOMPILE_WARNINGS_ARE_ERRORS,
            0,
            &mut code,
            Some(&mut diagnostic),
        )
    } {
        let text = diagnostic.map(|b| unsafe {
            String::from_utf8_lossy(std::slice::from_raw_parts(
                b.GetBufferPointer().cast::<u8>(),
                b.GetBufferSize(),
            ))
            .into_owned()
        });
        panic!("actual strict owned LDR gain SM5 compile {e:?} {text:?}");
    }
    let code = code.unwrap();
    gain_program(unsafe {
        std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
    })
}
fn chart_pixels(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
) -> Vec<[u8; 4]> {
    let mut result = Vec::new();
    pixel_rows(device, context, texture, |_, row| {
        result.extend_from_slice(row.as_chunks::<4>().0)
    });
    result
}
fn present_chart(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    chain: &IDXGISwapChain1,
    selected: &ID3D11Texture2D,
    expected_actual: &[[u8; 4]],
) -> HRESULT {
    let back: ID3D11Texture2D = unsafe { chain.GetBuffer(0) }.unwrap();
    assert_ne!(identity(&back), identity(selected));
    unsafe {
        context.CopyResource(&back, selected);
    }
    assert_eq!(chart_pixels(device, context, &back), expected_actual);
    drop(back);
    owner_present(context, chain)
}
fn expected_gain(code: u8, gain: f32) -> u8 {
    let c = f64::from(code) / 255.0;
    let linear = if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    };
    let adjusted = (linear * f64::from(gain)).clamp(0.0, 1.0);
    let encoded = if adjusted <= 0.0031308 {
        adjusted * 12.92
    } else {
        1.055 * adjusted.powf(1.0 / 2.4) - 0.055
    };
    (encoded * 255.0).round() as u8
}
fn gain_witness(
    bridge: &mut OwnedColorBridge,
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    chain: &IDXGISwapChain1,
    foreign: &HostColor,
    before: &NativeState,
) {
    let program = compiled_gain();
    let subject = Subject::OwnedSyntheticHost;
    let extent = [4, 3];
    let base = source(device, extent);
    // Both transfer breakpoints, dark/highlight, clipping and independent
    // alpha codes; all source bytes exactly read back from actual GPU texture.
    let chart: [[u8; 4]; 12] = [
        [0, 0, 0, 0],
        [1, 5, 10, 1],
        [10, 11, 12, 17],
        [13, 15, 20, 87],
        [32, 64, 127, 128],
        [190, 254, 255, 255],
        [255, 255, 255, 7],
        [14, 7, 21, 254],
        [200, 180, 144, 42],
        [8, 9, 10, 76],
        [251, 120, 31, 200],
        [111, 127, 128, 100],
    ];
    unsafe {
        context.UpdateSubresource(&base.texture, 0, None, chart.as_ptr().cast(), 16, 0);
    }
    assert_eq!(chart_pixels(device, context, &base.texture), chart);
    for value in [f32::NAN, f32::INFINITY, 0.499, 2.001] {
        assert_eq!(LdrGain::new(value), Err(BridgeError::InvalidGain));
    }
    let active = LdrGain::new(0.5).unwrap();
    let missing = LdrGainSetup {
        gain: active,
        program: None,
    };
    assert!(matches!(
        unsafe {
            bridge.with_gain_generation::<()>(subject, device, context, extent, missing, |_| {
                panic!("missing program callback")
            })
        },
        Err(BridgeError::MissingGainProgram)
    ));
    // A verified self-consistent manifest is not native ABI proof: the actual
    // shipped copy PS lacks this CB/resource ABI and cannot be admitted.
    let wrong = gain_program(include_bytes!(
        "../../../../shaders/post/reference-sm5/copy_ps.dxbc"
    ));
    let wrong = LdrGainSetup {
        gain: active,
        program: Some(&wrong),
    };
    assert!(matches!(
        unsafe {
            bridge.with_gain_generation::<()>(subject, device, context, extent, wrong, |_| {
                panic!("wrong ABI callback")
            })
        },
        Err(BridgeError::ShaderAbi)
    ));
    assert_eq!(&snapshot(context), before);
    let mut statuses = Vec::new();
    for gain in [0.5, 2.0, 1.0] {
        let setup = LdrGainSetup {
            gain: LdrGain::new(gain).unwrap(),
            program: (gain != 1.0).then_some(&program),
        };
        let end = unsafe { bridge.with_gain_generation(subject, device, context, extent, setup, |g| {
            let token = g.token();
            let identity_gain = gain == 1.0;
            if identity_gain {
                assert_eq!(g.private_stats(), None);
            } else {
                let stats = g.private_stats().unwrap();
                assert_eq!((stats.allocations, stats.logical_bytes), (1, 48));
            }
            statuses.push(g.submit(frame(&base, token, 1), Choice::LdrGain, |receipt| {
                let selected = receipt.exports().next().unwrap();
                assert_eq!(receipt.logical().bypass(), identity_gain);
                assert_eq!(identity(selected.texture()) == identity(&base.texture), identity_gain);
                assert_eq!(&snapshot(context), before);
                let actual = chart_pixels(device, context, selected.texture());
                assert_eq!(actual.len(), chart.len());
                if identity_gain {
                    assert_eq!(actual, chart);
                } else {
                    for (src, dst) in chart.iter().zip(&actual) {
                        assert_eq!(dst[3], src[3]);
                        for c in 0..3 {
                            let expected = expected_gain(src[c], gain);
                            assert!(dst[c].abs_diff(expected) <= 1, "native gain={gain} src={src:?} dst={dst:?} c={c} expected={expected}");
                            if expected == 0 || expected == 255 { assert_eq!(dst[c], expected); }
                        }
                    }
                    assert_ne!(actual, chart);
                }
                Ok::<_, ()>(present_chart(device, context, chain, selected.texture(), &actual))
            }).unwrap());
            let draws = u64::from(!identity_gain);
            assert_eq!((g.issued_draws(), g.issued_dispatches()), (draws, 0));
            if !identity_gain {
                statuses.push(g.submit(frame(&base, token, 2), Choice::Off, |receipt| {
                    let selected = receipt.exports().next().unwrap();
                    assert!(receipt.logical().bypass());
                    assert_eq!(identity(selected.texture()), identity(&base.texture));
                    assert_eq!(&snapshot(context), before);
                    Ok::<_, ()>(present_chart(device, context, chain, selected.texture(), &chart))
                }).unwrap());
                // Actual foreign device texture cannot admit the active pass.
                assert!(matches!(g.submit(frame(foreign, token, 3), Choice::LdrGain, |_| panic!("foreign gain callback")), Err::<(),_>(FrameError::<()>::UseOriginal(BridgeError::Graph(GraphError::ForeignDevice(_))))));
            }
            assert_eq!((g.issued_draws(),g.issued_dispatches()), (draws,0));
            assert_eq!(chart_pixels(device, context, &base.texture), chart);
            assert_eq!(&snapshot(context), before);
        }) }.unwrap();
        assert_eq!(end.rejected_or_faulted, gain != 1.0);
        if let Some(stats) = end.retired_arena {
            assert_eq!(stats.native_refs, 0);
        }
    }
    rtv_presentation_witness(bridge, device, context, chain, &program, &chart, before);
    assert_eq!(statuses.len(), 5);
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout,"OWNED_FINAL_LDR_GAIN_OK actual_owner_present_statuses={:?} active_gain_draws=2 identity_off=1 off_after_gain=2 applied_effects=0 game=0", statuses.iter().map(|hr|hr.0).collect::<Vec<_>>()).unwrap();
    stdout.flush().unwrap();
}

struct RtvColor {
    texture: ID3D11Texture2D,
    rtv: ID3D11RenderTargetView,
    extent: [u32; 2],
}
impl RtvColor {
    fn new(device: &ID3D11Device, [width, height]: [u32; 2], chart: &[[u8; 4]; 12]) -> Self {
        assert_eq!(width * height, chart.len() as u32);
        let mut texture = None;
        unsafe {
            device
                .CreateTexture2D(
                    &D3D11_TEXTURE2D_DESC {
                        Width: width,
                        Height: height,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                        SampleDesc: DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                        ..Default::default()
                    },
                    Some(&D3D11_SUBRESOURCE_DATA {
                        pSysMem: chart.as_ptr().cast(),
                        SysMemPitch: width * 4,
                        ..Default::default()
                    }),
                    Some(&mut texture),
                )
                .unwrap();
        }
        let texture = texture.unwrap();
        let mut rtv = None;
        unsafe { device.CreateRenderTargetView(&texture, None, Some(&mut rtv)) }.unwrap();
        Self {
            texture,
            rtv: rtv.unwrap(),
            extent: [width, height],
        }
    }

    fn setup<'a>(&'a self, gain: LdrGainSetup<'a>) -> PresentationSetup<'a> {
        PresentationSetup {
            original: &self.texture,
            rtv: &self.rtv,
            extent: self.extent,
            gain,
        }
    }

    fn offer(
        &self,
        token: gge_gfx_d3d11::owned_color_bridge::ColorGenerationToken,
        serial: u64,
    ) -> PresentationFrame<'_> {
        PresentationFrame {
            subject: Subject::OwnedSyntheticHost,
            generation: token,
            offer: HostOfferV1::owned_final_srgb_no_hud(
                self.extent,
                token,
                NonZeroU64::new(serial).unwrap(),
            ),
            original: &self.texture,
            rtv: &self.rtv,
        }
    }
}

fn rtv_presentation_witness(
    bridge: &mut OwnedColorBridge,
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    chain: &IDXGISwapChain1,
    program: &gge_shader_pack::VerifiedLdrGainProgram,
    chart: &[[u8; 4]; 12],
    before: &NativeState,
) {
    let subject = Subject::OwnedSyntheticHost;
    let original = RtvColor::new(device, [4, 3], chart);
    let scalar = 1.5;
    let mut statuses = Vec::new();
    let first = unsafe {
        bridge.with_presentation_gain_generation(
            subject,
            device,
            context,
            original.setup(LdrGainSetup {
                gain: LdrGain::new(scalar).unwrap(),
                program: Some(program),
            }),
            |g| {
                let token = g.token();
                let mut active = 0;
                for (serial, choice) in (1..=3).zip([
                    PresentationChoice::Off,
                    PresentationChoice::Gain,
                    PresentationChoice::Off,
                ]) {
                    let is_gain = choice == PresentationChoice::Gain;
                    let status = g
                        .submit(original.offer(token, serial), choice, |receipt| {
                            let selected = receipt.texture();
                            assert_eq!(receipt.generation(), token);
                            assert_eq!(receipt.submission().get(), serial);
                            assert_eq!(
                                receipt.route(),
                                if is_gain {
                                    PresentationRoute::Gain
                                } else {
                                    PresentationRoute::Original
                                },
                            );
                            assert_eq!(identity(selected) == identity(&original.texture), !is_gain);
                            assert_eq!(&snapshot(context), before);
                            let actual = chart_pixels(device, context, selected);
                            if is_gain {
                                assert_eq!(actual.len(), chart.len());
                                for (src, dst) in chart.iter().zip(&actual) {
                                    assert_eq!(dst[3], src[3]);
                                    for c in 0..3 {
                                        let expected = expected_gain(src[c], scalar);
                                        assert!(dst[c].abs_diff(expected) <= 1);
                                    }
                                }
                                assert_ne!(actual.as_slice(), chart);
                            } else {
                                assert_eq!(actual.as_slice(), chart);
                            }
                            Ok::<_, ()>(present_chart(device, context, chain, selected, &actual))
                        })
                        .unwrap();
                    active += u64::from(is_gain);
                    assert_eq!((g.issued_copies(), g.issued_draws()), (active, active));
                    assert_eq!(g.last_accepted().unwrap().get(), serial);
                    statuses.push(status.0);
                }
                let mut rtvs: [Option<ID3D11RenderTargetView>; 8] = std::array::from_fn(|_| None);
                let mut depth = None;
                context.OMGetRenderTargets(Some(&mut rtvs), Some(&mut depth));
                context.OMSetRenderTargets(
                    Some(&[Some(original.rtv.clone())]),
                    None::<&ID3D11DepthStencilView>,
                );
                let bound = snapshot(context);
                assert_ne!(&bound, before);
                assert!(matches!(
                    g.submit(original.offer(token, 4), PresentationChoice::Gain, |_| {
                        panic!("still-bound loan consumer")
                    }),
                    Err::<(), _>(PresentationFrameError::<()>::Rejected(
                        PresentationError::StillBound
                    ))
                ));
                assert_eq!(snapshot(context), bound);
                assert_eq!(g.last_accepted().unwrap().get(), 3);
                assert_eq!((g.issued_copies(), g.issued_draws()), (1, 1));
                context.OMSetRenderTargets(Some(&rtvs), depth.as_ref());
                assert_eq!(&snapshot(context), before);
                assert_eq!(
                    chart_pixels(device, context, &original.texture).as_slice(),
                    chart
                );
                (g.issued_copies(), g.issued_draws())
            },
        )
    }
    .unwrap();
    assert!(first.rejected_or_faulted);
    assert_eq!(first.retired_arena.unwrap().native_refs, 0);

    let extent = [3, 4];
    // The own host performs a real resize only after the previous closure ends.
    unsafe {
        chain.ResizeBuffers(
            0,
            extent[0],
            extent[1],
            DXGI_FORMAT_UNKNOWN,
            DXGI_SWAP_CHAIN_FLAG(0),
        )
    }
    .unwrap();
    let resized = RtvColor::new(device, extent, chart);
    assert_ne!(identity(&resized.texture), identity(&original.texture));
    let identity_end = unsafe {
        bridge.with_presentation_gain_generation(
            subject,
            device,
            context,
            resized.setup(LdrGainSetup {
                gain: LdrGain::new(1.0).unwrap(),
                program: None,
            }),
            |g| {
                let token = g.token();
                assert_ne!(token, first.token);
                assert!(matches!(
                    g.submit(
                        resized.offer(first.token, 1),
                        PresentationChoice::Gain,
                        |_| { panic!("stale presentation token callback") }
                    ),
                    Err::<(), _>(PresentationFrameError::<()>::Rejected(
                        PresentationError::Bridge(BridgeError::StaleGeneration)
                    ))
                ));
                statuses.push(
                    g.submit(
                        resized.offer(token, 1),
                        PresentationChoice::Gain,
                        |receipt| {
                            assert_eq!(receipt.route(), PresentationRoute::Original);
                            assert_eq!(identity(receipt.texture()), identity(&resized.texture));
                            Ok::<_, ()>(present_chart(
                                device,
                                context,
                                chain,
                                receipt.texture(),
                                chart,
                            ))
                        },
                    )
                    .unwrap()
                    .0,
                );
                let mut unknown = resized.offer(token, 2);
                unknown.offer.stage_tag = 0;
                assert!(matches!(
                    g.submit(unknown, PresentationChoice::Off, |_| panic!(
                        "unverified stage callback"
                    )),
                    Err::<(), _>(PresentationFrameError::<()>::Rejected(
                        PresentationError::InvalidOffer
                    ))
                ));
                assert_eq!((g.issued_copies(), g.issued_draws()), (0, 0));
                assert_eq!(g.last_accepted().unwrap().get(), 1);
                assert_eq!(&snapshot(context), before);
            },
        )
    }
    .unwrap();
    assert!(identity_end.rejected_or_faulted);
    assert!(identity_end.retired_arena.is_none());
    assert_eq!(statuses.len(), 4);
    let mut stdout = std::io::stdout().lock();
    writeln!(
        stdout,
        "OWNED_RTV_ONLY_PRESENTATION_OK owner_present_statuses={statuses:?} native_copies={} native_draws={} applied_effects=0 game=0",
        first.value.0,
        first.value.1,
    )
    .unwrap();
    stdout.flush().unwrap();
}
