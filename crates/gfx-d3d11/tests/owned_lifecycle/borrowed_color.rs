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
            HostOfferV1, HostPreHudOfferV1, HudFrame, PreHudFrame, PreHudReceipt, PreHudSetup,
            PresentationChoice, PresentationError, PresentationFrame, PresentationFrameError,
            PresentationRoute, PresentationSetup,
            backbuffer::{BackbufferError, BackbufferFrame, BackbufferRoute, BackbufferSetup},
            events::{
                BeforePresentError, EventError, EventFrame, EventSetup, OwnerReportedStatus,
                PreparedStamp,
            },
        },
    },
    pass_state::{Bindings, Graphics, PassOutcome, PassScope, Range, Shader},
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
        .with_current(foreign_epoch, |_, foreign_device, foreign_context| {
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
                    foreign_context,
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
fn prepare_chart(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    chain: &IDXGISwapChain1,
    selected: &ID3D11Texture2D,
    expected_actual: &[[u8; 4]],
) {
    let back: ID3D11Texture2D = unsafe { chain.GetBuffer(0) }.unwrap();
    assert_ne!(identity(&back), identity(selected));
    unsafe {
        context.CopyResource(&back, selected);
    }
    assert_eq!(chart_pixels(device, context, &back), expected_actual);
}
fn present_chart(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    chain: &IDXGISwapChain1,
    selected: &ID3D11Texture2D,
    expected_actual: &[[u8; 4]],
) -> HRESULT {
    prepare_chart(device, context, chain, selected, expected_actual);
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
    foreign_context: &ID3D11DeviceContext,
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
    pre_hud_witness(bridge, device, context, chain, &program, &chart, before);
    post_ui_event_witness(
        bridge,
        device,
        (context, foreign_context),
        chain,
        &program,
        &chart,
        before,
    );
    backbuffer_gain_witness(bridge, device, context, chain, &program, &chart, before);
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

// This is the developer host's own display composition, not the G01
// ExposurePreview/HudComposite graph. The original HUD HLSL remains exact:
// its real HDR/meter guards apply to that original entry only. The test
// host has an independently produced encoded LDR world and a separate HUD,
// so compile a distinct strict two-input entry with the same transfer math.
fn compiled_host_hud(device: &ID3D11Device) -> ID3D11PixelShader {
    const HUD: &str = include_str!("../../../../shaders/post/owned_hud_composite_ps.hlsl");
    const ENTRY: &str = r#"
float4 PSOwnedHostHud(float4 screen:SV_Position):SV_Target0
{
    uint w,h,hw,hh;
    SceneDisplay.GetDimensions(w,h);HudDisplay.GetDimensions(hw,hh);
    uint2 p=uint2(screen.xy);
    if(w!=hw||h!=hh||w==0u||h==0u||w>4096u||h>4096u||any(p>=uint2(w,h))) discard;
    float4 scene=SceneDisplay.Load(int3(p,0));
    float4 hud=HudDisplay.Load(int3(p,0));
    if(hud.a==0.f) return scene;
    if(hud.a==1.f||scene.a==0.f) return hud;
    float keep=scene.a*(1.f-hud.a);
    float alpha=hud.a+keep;
    float3 rgb=(decodeSrgb(hud.rgb)*hud.a+decodeSrgb(scene.rgb)*keep)/alpha;
    return float4(encodeSrgb(rgb),round(saturate(alpha)*255.f)/255.f);
}
"#;
    let source = format!("{HUD}\n{ENTRY}");
    let (mut code, mut diagnostic) = (None, None);
    if let Err(e) = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            s!("gge-owned-host-hud.hlsl"),
            None,
            None::<&ID3DInclude>,
            s!("PSOwnedHostHud"),
            s!("ps_5_0"),
            D3DCOMPILE_ENABLE_STRICTNESS
                | D3DCOMPILE_OPTIMIZATION_LEVEL3
                | D3DCOMPILE_WARNINGS_ARE_ERRORS,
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
        panic!("actual strict own-host two-input HUD compile {e:?} {detail:?}");
    }
    let code = code.unwrap();
    let bytes = unsafe {
        std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
    };
    assert!(bytes.len() <= 1024 * 1024 && bytes.starts_with(b"DXBC"));
    let mut raw = std::ptr::null_mut();
    unsafe {
        D3DReflect(
            bytes.as_ptr().cast(),
            bytes.len(),
            &ID3D11ShaderReflection::IID,
            &mut raw,
        )
        .unwrap();
    }
    assert!(!raw.is_null());
    let reflection = unsafe { ID3D11ShaderReflection::from_raw(raw) };
    let mut desc = D3D11_SHADER_DESC::default();
    unsafe { reflection.GetDesc(&mut desc).unwrap() };
    assert_eq!(
        (
            desc.Version,
            desc.ConstantBuffers,
            desc.BoundResources,
            desc.InputParameters,
            desc.OutputParameters
        ),
        (0x50, 0, 2, 1, 1),
    );
    let mut seen = [false; 2];
    for i in 0..2 {
        let mut b = D3D11_SHADER_INPUT_BIND_DESC::default();
        unsafe { reflection.GetResourceBindingDesc(i, &mut b).unwrap() };
        assert_eq!(
            (b.Type, b.Dimension, b.ReturnType, b.BindCount),
            (
                D3D_SIT_TEXTURE,
                D3D_SRV_DIMENSION_TEXTURE2D,
                D3D_RETURN_TYPE_FLOAT,
                1
            )
        );
        let slot = b.BindPoint as usize;
        assert!(slot < seen.len() && !seen[slot]);
        assert_eq!(
            unsafe { b.Name.to_string().unwrap() },
            ["SceneDisplay", "HudDisplay"][slot]
        );
        seen[slot] = true;
    }
    assert_eq!(seen, [true; 2]);
    let (mut input, mut output) = (
        D3D11_SIGNATURE_PARAMETER_DESC::default(),
        D3D11_SIGNATURE_PARAMETER_DESC::default(),
    );
    unsafe {
        reflection.GetInputParameterDesc(0, &mut input).unwrap();
        reflection.GetOutputParameterDesc(0, &mut output).unwrap();
    }
    assert_eq!(
        (
            input.SystemValueType,
            input.SemanticIndex,
            input.ComponentType
        ),
        (D3D_NAME_POSITION, 0, D3D_REGISTER_COMPONENT_FLOAT32)
    );
    assert_eq!(
        (
            output.SystemValueType,
            output.SemanticIndex,
            output.ComponentType,
            output.Mask
        ),
        (D3D_NAME_TARGET, 0, D3D_REGISTER_COMPONENT_FLOAT32, 15)
    );
    let mut ps = None;
    unsafe {
        device
            .CreatePixelShader(bytes, None::<&ID3D11ClassLinkage>, Some(&mut ps))
            .unwrap()
    };
    ps.unwrap()
}

struct SampledColor {
    texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
}
impl SampledColor {
    fn new(device: &ID3D11Device, [width, height]: [u32; 2]) -> Self {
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
                        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                        ..Default::default()
                    },
                    None,
                    Some(&mut texture),
                )
                .unwrap();
        }
        let texture = texture.unwrap();
        let mut srv = None;
        unsafe {
            device
                .CreateShaderResourceView(&texture, None, Some(&mut srv))
                .unwrap()
        };
        Self {
            texture,
            srv: srv.unwrap(),
        }
    }
}

fn expected_hud(world: [u8; 4], hud: [u8; 4]) -> [u8; 4] {
    if hud[3] == 0 {
        return world;
    }
    if hud[3] == 255 || world[3] == 0 {
        return hud;
    }
    let decode = |code: u8| {
        let x = f64::from(code) / 255.0;
        if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    };
    let encode = |linear: f64| {
        let x = linear.clamp(0.0, 1.0);
        let y = if x <= 0.0031308 {
            12.92 * x
        } else {
            1.055 * x.powf(1.0 / 2.4) - 0.055
        };
        (y * 255.0).round_ties_even() as u8
    };
    let ha = f64::from(hud[3]) / 255.0;
    let keep = f64::from(world[3]) / 255.0 * (1.0 - ha);
    let alpha = ha + keep;
    let mut result = [0; 4];
    for c in 0..3 {
        result[c] = encode((decode(hud[c]) * ha + decode(world[c]) * keep) / alpha);
    }
    result[3] = (alpha * 255.0).round_ties_even() as u8;
    result
}

/// All host-side resources are allocated before its own generation.
/// A world SRV staging copy plus a real guarded HUD draw are the mandatory
/// original host composition on OFF and ON, not optional GGE work.
struct HostHudComposer {
    hud: SampledColor,
    world: SampledColor,
    output: HostColor,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    raster: ID3D11RasterizerState,
    extent: [u32; 2],
}
impl HostHudComposer {
    fn new(device: &ID3D11Device, extent: [u32; 2]) -> Self {
        let (mut vs, mut raster) = (None, None);
        unsafe {
            device
                .CreateVertexShader(VS, None::<&ID3D11ClassLinkage>, Some(&mut vs))
                .unwrap();
            device
                .CreateRasterizerState(
                    &D3D11_RASTERIZER_DESC {
                        FillMode: D3D11_FILL_SOLID,
                        CullMode: D3D11_CULL_NONE,
                        DepthClipEnable: true.into(),
                        ScissorEnable: true.into(),
                        ..Default::default()
                    },
                    Some(&mut raster),
                )
                .unwrap();
        }
        Self {
            hud: SampledColor::new(device, extent),
            world: SampledColor::new(device, extent),
            output: source(device, extent),
            vs: vs.unwrap(),
            ps: compiled_host_hud(device),
            raster: raster.unwrap(),
            extent,
        }
    }

    fn setup<'a>(&'a self, world: &'a RtvColor, gain: LdrGainSetup<'a>) -> PreHudSetup<'a> {
        PreHudSetup {
            world: world.setup(gain),
            hud: &self.hud.texture,
            hud_srv: &self.hud.srv,
        }
    }
    fn frame<'a>(
        &'a self,
        world: &'a RtvColor,
        token: gge_gfx_d3d11::owned_color_bridge::ColorGenerationToken,
        serial: u64,
    ) -> PreHudFrame<'a> {
        let submission = NonZeroU64::new(serial).unwrap();
        PreHudFrame {
            offer: HostPreHudOfferV1::owned_world_and_hud(self.extent, token, submission),
            world: world.offer(token, serial),
            hud: HudFrame {
                subject: Subject::OwnedSyntheticHost,
                generation: token,
                submission,
                texture: &self.hud.texture,
                srv: &self.hud.srv,
            },
        }
    }

    fn produce(
        &self,
        context: &ID3D11DeviceContext,
        world: &RtvColor,
        colors: &[[u8; 4]; 12],
        hud: &[[u8; 4]; 12],
    ) {
        // This cooperating owner actually writes both independent stages
        // before each submission; the bridge does not manufacture either.
        unsafe {
            context.UpdateSubresource(
                &world.texture,
                0,
                None,
                colors.as_ptr().cast(),
                self.extent[0] * 4,
                0,
            );
            context.UpdateSubresource(
                &self.hud.texture,
                0,
                None,
                hud.as_ptr().cast(),
                self.extent[0] * 4,
                0,
            );
        }
    }

    fn compose(
        &self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        receipt: PreHudReceipt<'_>,
    ) -> Vec<[u8; 4]> {
        let selected = receipt.world().texture();
        let ids = [
            identity(selected),
            identity(receipt.hud()),
            identity(&self.world.texture),
            identity(&self.output.texture),
        ];
        for (i, id) in ids.iter().enumerate() {
            assert!(!ids[..i].contains(id));
        }
        assert_eq!(identity(receipt.hud()), identity(&self.hud.texture));
        assert_eq!(identity(receipt.hud_srv()), identity(&self.hud.srv));
        // Owner's separate preallocated staging copy is mandatory for its
        // compositor even when the exact original world is RTV-only.
        unsafe {
            context.CopyResource(&self.world.texture, selected);
            device.GetDeviceRemovedReason().unwrap();
        }
        let [w, h] = self.extent;
        let reads = [
            Some(self.world.srv.clone()),
            Some(receipt.hud_srv().clone()),
        ];
        let targets = [Some(self.output.rtv.clone())];
        let viewports = [D3D11_VIEWPORT {
            Width: w as f32,
            Height: h as f32,
            MaxDepth: 1.0,
            ..Default::default()
        }];
        let scissors = [RECT {
            right: w as i32,
            bottom: h as i32,
            ..Default::default()
        }];
        let pass = Graphics {
            vertex: Shader {
                shader: &self.vs,
                classes: &[],
            },
            pixel: Shader {
                shader: &self.ps,
                classes: &[],
            },
            vertex_bindings: Bindings::default(),
            pixel_bindings: Bindings {
                reads: Range {
                    start: 0,
                    values: &reads,
                },
                ..Default::default()
            },
            targets: &targets,
            depth: None,
            blend: None,
            blend_factor: [0.0; 4],
            sample_mask: u32::MAX,
            depth_stencil: None,
            stencil_ref: 0,
            rasterizer: Some(&self.raster),
            viewports: &viewports,
            scissors: &scissors,
        };
        let mut scope = unsafe { PassScope::attach(context) }.unwrap();
        assert!(matches!(
            unsafe { scope.with_graphics(true, &pass, |draw| draw.draw()) }.unwrap(),
            PassOutcome::Executed(())
        ));
        drop(scope);
        chart_pixels(device, context, &self.output.texture)
    }
}

fn pre_hud_witness(
    bridge: &mut OwnedColorBridge,
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    chain: &IDXGISwapChain1,
    program: &gge_shader_pack::VerifiedLdrGainProgram,
    chart: &[[u8; 4]; 12],
    before: &NativeState,
) {
    // The previous RTV-only witness left this actual chain at 3x4.
    let subject = Subject::OwnedSyntheticHost;
    let extent = [3, 4];
    let hud = std::array::from_fn::<_, 12, _>(|i| {
        [
            (i * 19 + 5) as u8,
            (i * 13 + 49) as u8,
            93,
            [0, 255, 64, 128, 191][i % 5],
        ]
    });
    let (mut statuses, mut host_work) = (Vec::new(), 0u64);
    let first = {
        let original = RtvColor::new(device, extent, chart);
        let host = HostHudComposer::new(device, extent);
        let replacement = SampledColor::new(device, extent);
        let gain = 1.5;
        let end = unsafe {
            bridge.with_pre_hud_gain_generation(
                subject,
                device,
                context,
                host.setup(
                    &original,
                    LdrGainSetup {
                        gain: LdrGain::new(gain).unwrap(),
                        program: Some(program),
                    },
                ),
                |g| {
                    let token = g.token();
                    let mut original_composite = None;
                    for (serial, choice) in (1..=3).zip([
                        PresentationChoice::Off,
                        PresentationChoice::Gain,
                        PresentationChoice::Off,
                    ]) {
                        host.produce(context, &original, chart, &hud);
                        let active = choice == PresentationChoice::Gain;
                        let status = g
                            .submit(host.frame(&original, token, serial), choice, |receipt| {
                                let world = receipt.world();
                                assert_eq!(
                                    (world.generation(), world.submission().get()),
                                    (token, serial)
                                );
                                assert_eq!(
                                    world.route(),
                                    if active {
                                        PresentationRoute::Gain
                                    } else {
                                        PresentationRoute::Original
                                    }
                                );
                                assert_eq!(
                                    identity(world.texture()) == identity(&original.texture),
                                    !active
                                );
                                assert_eq!(&snapshot(context), before);
                                let selected = chart_pixels(device, context, world.texture());
                                for (src, dst) in chart.iter().zip(&selected) {
                                    assert_eq!(dst[3], src[3]);
                                    for c in 0..3 {
                                        if active {
                                            assert!(
                                                dst[c].abs_diff(expected_gain(src[c], gain)) <= 1
                                            );
                                        } else {
                                            assert_eq!(dst[c], src[c]);
                                        }
                                    }
                                }
                                if active {
                                    assert_ne!(selected.as_slice(), chart);
                                }
                                let actual = host.compose(device, context, receipt);
                                for ((world, hud_pixel), result) in
                                    selected.iter().zip(&hud).zip(&actual)
                                {
                                    let expected = expected_hud(*world, *hud_pixel);
                                    if matches!(hud_pixel[3], 0 | 255) || world[3] == 0 {
                                        assert_eq!(*result, expected);
                                    } else {
                                        assert!(
                                            result
                                                .iter()
                                                .zip(expected)
                                                .all(|(a, b)| a.abs_diff(b) <= 1)
                                        );
                                    }
                                }
                                if let Some(old) = &original_composite {
                                    if active {
                                        assert_ne!(&actual, old);
                                    } else {
                                        assert_eq!(&actual, old);
                                    }
                                } else {
                                    original_composite = Some(actual.clone());
                                }
                                assert_eq!(
                                    chart_pixels(device, context, &original.texture).as_slice(),
                                    chart
                                );
                                assert_eq!(
                                    chart_pixels(device, context, &host.hud.texture).as_slice(),
                                    &hud
                                );
                                assert_eq!(&snapshot(context), before);
                                let status = present_chart(
                                    device,
                                    context,
                                    chain,
                                    &host.output.texture,
                                    &actual,
                                );
                                host_work += 1;
                                Ok::<_, ()>(status)
                            })
                            .unwrap();
                        let count = u64::from(serial >= 2);
                        assert_eq!((g.issued_copies(), g.issued_draws()), (count, count));
                        assert_eq!(g.last_accepted().unwrap().get(), serial);
                        statuses.push(status.0);
                    }
                    // Fresh, otherwise exact current pair. The owner
                    // actually binds its HUD in PS t1 before the attempt;
                    // both that binding and all prior accepted state survive.
                    host.produce(context, &original, chart, &hud);
                    let mut prior = [None];
                    context.PSGetShaderResources(1, Some(&mut prior));
                    context.PSSetShaderResources(1, Some(&[Some(host.hud.srv.clone())]));
                    let bound = snapshot(context);
                    assert_ne!(&bound, before);
                    assert!(matches!(
                        g.submit(
                            host.frame(&original, token, 4),
                            PresentationChoice::Gain,
                            |_| { panic!("still-bound HUD callback") }
                        ),
                        Err::<(), _>(PresentationFrameError::<()>::Rejected(
                            PresentationError::StillBound
                        ))
                    ));
                    assert_eq!(snapshot(context), bound);
                    assert_eq!((g.issued_copies(), g.issued_draws()), (1, 1));
                    assert_eq!(g.last_accepted().unwrap().get(), 3);
                    context.PSSetShaderResources(1, Some(&prior));
                    assert_eq!(&snapshot(context), before);
                    (g.issued_copies(), g.issued_draws())
                },
            )
        }
        .unwrap();
        assert!(end.rejected_or_faulted);
        assert_eq!(end.retired_arena.unwrap().native_refs, 0);
        // Keep the independent fixed-HUD identity refusal as well. A
        // retired active scope cannot qualify a second attempt; this
        // identity-only scope needs no optional setup or accepted frame.
        let rejected = unsafe {
            bridge.with_pre_hud_gain_generation(
                subject,
                device,
                context,
                host.setup(
                    &original,
                    LdrGainSetup {
                        gain: LdrGain::new(1.0).unwrap(),
                        program: None,
                    },
                ),
                |g| {
                    let mut wrong = host.frame(&original, g.token(), 1);
                    wrong.hud.texture = &replacement.texture;
                    wrong.hud.srv = &replacement.srv;
                    assert!(matches!(
                        g.submit(wrong, PresentationChoice::Gain, |_| panic!(
                            "foreign HUD callback"
                        )),
                        Err::<(), _>(PresentationFrameError::<()>::Rejected(
                            PresentationError::WrongHud
                        ))
                    ));
                    assert_eq!((g.issued_copies(), g.issued_draws()), (0, 0));
                    assert!(g.last_accepted().is_none());
                    assert_eq!(&snapshot(context), before);
                },
            )
        }
        .unwrap();
        assert!(rejected.rejected_or_faulted && rejected.retired_arena.is_none());
        end
    };
    // All previous owner composition and bridge generation resources ended
    // before native resize. No backbuffer is retained across Present/resize.
    let extent = [4, 3];
    unsafe {
        chain
            .ResizeBuffers(
                0,
                extent[0],
                extent[1],
                DXGI_FORMAT_UNKNOWN,
                DXGI_SWAP_CHAIN_FLAG(0),
            )
            .unwrap()
    };
    let original = RtvColor::new(device, extent, chart);
    let host = HostHudComposer::new(device, extent);
    let identity_end = unsafe {
        bridge.with_pre_hud_gain_generation(
            subject,
            device,
            context,
            host.setup(
                &original,
                LdrGainSetup {
                    gain: LdrGain::new(1.0).unwrap(),
                    program: None,
                },
            ),
            |g| {
                let token = g.token();
                assert_ne!(token, first.token);
                assert!(matches!(
                    g.submit(
                        host.frame(&original, first.token, 1),
                        PresentationChoice::Gain,
                        |_| panic!("old joint generation")
                    ),
                    Err::<(), _>(PresentationFrameError::<()>::Rejected(
                        PresentationError::Bridge(BridgeError::StaleGeneration)
                    ))
                ));
                host.produce(context, &original, chart, &hud);
                statuses.push(
                    g.submit(
                        host.frame(&original, token, 1),
                        PresentationChoice::Gain,
                        |receipt| {
                            assert_eq!(receipt.world().route(), PresentationRoute::Original);
                            assert_eq!(
                                identity(receipt.world().texture()),
                                identity(&original.texture)
                            );
                            let actual = host.compose(device, context, receipt);
                            for ((world, hud_pixel), result) in chart.iter().zip(&hud).zip(&actual)
                            {
                                let expected = expected_hud(*world, *hud_pixel);
                                if matches!(hud_pixel[3], 0 | 255) || world[3] == 0 {
                                    assert_eq!(*result, expected);
                                } else {
                                    assert!(
                                        result
                                            .iter()
                                            .zip(expected)
                                            .all(|(a, b)| a.abs_diff(b) <= 1)
                                    );
                                }
                            }
                            assert_eq!(
                                chart_pixels(device, context, &host.hud.texture).as_slice(),
                                &hud
                            );
                            assert_eq!(&snapshot(context), before);
                            host_work += 1;
                            Ok::<_, ()>(present_chart(
                                device,
                                context,
                                chain,
                                &host.output.texture,
                                &actual,
                            ))
                        },
                    )
                    .unwrap()
                    .0,
                );
                let mut stale = host.frame(&original, token, 2);
                stale.hud.submission = NonZeroU64::new(1).unwrap();
                assert!(matches!(
                    g.submit(stale, PresentationChoice::Off, |_| panic!("old HUD serial")),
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
    assert!(identity_end.rejected_or_faulted && identity_end.retired_arena.is_none());
    assert_eq!((host_work, statuses.len()), (4, 4));
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout,"OWNED_PREHUD_PRESENTATION_OK owner_present_statuses={statuses:?} native_copies={} native_draws={} host_world_copies={host_work} host_hud_draws={host_work} applied_effects=0 game=0",first.value.0,first.value.1).unwrap();
    stdout.flush().unwrap();
}

// Actual owner-created final color AFTER its independent opaque UI patch;
// this is intentionally not the preceding separate straight-alpha PreHUD
// path. The whole-image gain is expected to change even the authored UI.
const POST_UI_PATCH: [u8; 4] = [43, 127, 201, 255];
fn post_ui_pixels(
    context: &ID3D11DeviceContext,
    original: &RtvColor,
    patch: &HostColor,
    chart: &[[u8; 4]; 12],
) -> [[u8; 4]; 12] {
    unsafe {
        context.UpdateSubresource(
            &original.texture,
            0,
            None,
            chart.as_ptr().cast(),
            original.extent[0] * 4,
            0,
        );
        context.CopySubresourceRegion(&original.texture, 0, 1, 1, 0, &patch.texture, 0, None);
    }
    let mut expected = *chart;
    expected[(original.extent[0] + 1) as usize] = POST_UI_PATCH;
    expected
}
fn post_ui_setup<'a>(
    chain: &'a IDXGISwapChain1,
    original: &'a RtvColor,
    gain: LdrGainSetup<'a>,
) -> EventSetup<'a> {
    EventSetup {
        chain,
        presentation: original.setup(gain),
    }
}
fn post_ui_offer<'a>(
    chain: &'a IDXGISwapChain1,
    original: &'a RtvColor,
    generation: gge_gfx_d3d11::owned_color_bridge::ColorGenerationToken,
    serial: u64,
) -> EventFrame<'a> {
    EventFrame {
        chain,
        frame: PresentationFrame {
            subject: Subject::OwnedSyntheticHost,
            generation,
            // A distinct explicit stage from the actual composed producer;
            // do not relabel an old no-HUD or PreHUD receipt.
            offer: HostOfferV1::owned_post_ui_srgb(
                original.extent,
                generation,
                NonZeroU64::new(serial).unwrap(),
            ),
            original: &original.texture,
            rtv: &original.rtv,
        },
    }
}

fn post_ui_event_witness(
    bridge: &mut OwnedColorBridge,
    device: &ID3D11Device,
    contexts: (&ID3D11DeviceContext, &ID3D11DeviceContext),
    chain: &IDXGISwapChain1,
    program: &gge_shader_pack::VerifiedLdrGainProgram,
    chart: &[[u8; 4]; 12],
    before: &NativeState,
) {
    let (context, foreign_context) = contexts;
    let subject = Subject::OwnedSyntheticHost;
    let extent = [4, 3]; // preceding genuine PreHUD owner resize
    let other_window = Window::new();
    let other_chain = swapchain(device, other_window.0, layout(extent[0], extent[1]));
    assert_ne!(identity(chain), identity(&other_chain));
    let patch = source(device, [1, 1]);
    unsafe {
        context.ClearRenderTargetView(
            &patch.rtv,
            &POST_UI_PATCH.map(|code| f32::from(code) / 255.0),
        );
    }
    let mut host_compositions = 0u32;
    let mut host_copies = 0u32;
    let mut actual_present_statuses = Vec::new();
    // A real independent second chain, same format/extent/device. Its
    // ordinary owner-only baseline is not a notification for chain A.
    {
        let other_original = RtvColor::new(device, extent, chart);
        let expected = post_ui_pixels(context, &other_original, &patch, chart);
        host_compositions += 1;
        prepare_chart(
            device,
            context,
            &other_chain,
            &other_original.texture,
            &expected,
        );
        host_copies += 1;
        actual_present_statuses.push(owner_present(context, &other_chain).0);
    }
    let first = {
        let original = RtvColor::new(device, extent, chart);
        let identity_gain = LdrGainSetup {
            gain: LdrGain::new(1.0).unwrap(),
            program: None,
        };
        // Same actual selected device, but a separate actual foreign
        // immediate context cannot qualify the native owning route.
        assert!(matches!(
            unsafe {
                bridge.with_post_ui_event_generation::<()>(
                    subject,
                    device,
                    foreign_context,
                    post_ui_setup(chain, &original, identity_gain),
                    |_| panic!("foreign event context"),
                )
            },
            Err(EventError::Presentation(PresentationError::Bridge(
                BridgeError::ForeignDevice
            )))
        ));
        // An actual native other-format RTV is not an ordinary final
        // encoded RGBA8 offer, even on the rightful device/chain.
        let (mut wrong_texture, mut wrong_rtv) = (None, None);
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
                        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                        ..Default::default()
                    },
                    None,
                    Some(&mut wrong_texture),
                )
                .unwrap();
            device
                .CreateRenderTargetView(wrong_texture.as_ref().unwrap(), None, Some(&mut wrong_rtv))
                .unwrap();
        }
        let wrong_texture = wrong_texture.unwrap();
        let wrong_rtv = wrong_rtv.unwrap();
        assert!(matches!(
            unsafe {
                bridge.with_post_ui_event_generation::<()>(
                    subject,
                    device,
                    context,
                    EventSetup {
                        chain,
                        presentation: PresentationSetup {
                            original: &wrong_texture,
                            rtv: &wrong_rtv,
                            extent,
                            gain: LdrGainSetup {
                                gain: LdrGain::new(1.0).unwrap(),
                                program: None,
                            },
                        },
                    },
                    |_| panic!("wrong-format event callback"),
                )
            },
            Err(EventError::Presentation(PresentationError::InvalidTexture))
        ));
        let unverified = unsafe {
            bridge.with_post_ui_event_generation(
                subject,
                device,
                context,
                post_ui_setup(
                    chain,
                    &original,
                    LdrGainSetup {
                        gain: LdrGain::new(1.0).unwrap(),
                        program: None,
                    },
                ),
                |g| {
                    let old_meaning = EventFrame {
                        chain,
                        frame: original.offer(g.token(), 1),
                    };
                    assert!(matches!(
                        g.before_present(old_meaning, PresentationChoice::Off, |_| panic!(
                            "old no-HUD stage"
                        )),
                        Err::<(PreparedStamp, ()), _>(BeforePresentError::<()>::Color(
                            PresentationFrameError::<()>::Rejected(PresentationError::InvalidOffer)
                        ))
                    ));
                    assert!(g.pending().is_none() && g.last_prepared().is_none());
                    assert_eq!((g.issued_copies(), g.issued_draws()), (0, 0));
                },
            )
        }
        .unwrap();
        assert!(unverified.rejected_or_faulted && unverified.retired_arena.is_none());
        // The actual owner destination is already bound. A freshly
        // produced post-UI pair in this identity-only scope must refuse
        // before any callback, optional work or accepted preparation.
        let bound_end = unsafe {
            bridge.with_post_ui_event_generation(
                subject,
                device,
                context,
                post_ui_setup(
                    chain,
                    &original,
                    LdrGainSetup {
                        gain: LdrGain::new(1.0).unwrap(),
                        program: None,
                    },
                ),
                |g| {
                    let expected = post_ui_pixels(context, &original, &patch, chart);
                    host_compositions += 1;
                    assert_eq!(chart_pixels(device, context, &original.texture), expected);
                    let back: ID3D11Texture2D = chain.GetBuffer(0).unwrap();
                    let mut back_rtv = None;
                    device
                        .CreateRenderTargetView(&back, None, Some(&mut back_rtv))
                        .unwrap();
                    let back_rtv = back_rtv.unwrap();
                    let mut prior: [Option<ID3D11RenderTargetView>; 8] =
                        std::array::from_fn(|_| None);
                    let mut depth = None;
                    context.OMGetRenderTargets(Some(&mut prior), Some(&mut depth));
                    context.OMSetRenderTargets(
                        Some(&[Some(back_rtv.clone())]),
                        None::<&ID3D11DepthStencilView>,
                    );
                    let bound = snapshot(context);
                    assert_ne!(&bound, before);
                    assert_eq!(bound.rtvs[0], identity(&back_rtv).as_raw() as usize);
                    assert!(matches!(
                        g.before_present(
                            post_ui_offer(chain, &original, g.token(), 1),
                            PresentationChoice::Off,
                            |_| panic!("bound owner destination callback")
                        ),
                        Err::<(PreparedStamp, ()), _>(BeforePresentError::<()>::Color(
                            PresentationFrameError::<()>::Rejected(PresentationError::StillBound)
                        ))
                    ));
                    assert_eq!(snapshot(context), bound);
                    assert!(
                        g.pending().is_none()
                            && g.last_prepared().is_none()
                            && g.last_notified().is_none()
                    );
                    assert_eq!((g.issued_copies(), g.issued_draws()), (0, 0));
                    context.OMSetRenderTargets(Some(&prior), depth.as_ref());
                    assert_eq!(&snapshot(context), before);
                    // The fixture owns these deliberate temporary refs;
                    // both are dropped before any subsequent owner call.
                    drop(back_rtv);
                    drop(back);
                },
            )
        }
        .unwrap();
        assert!(bound_end.rejected_or_faulted && bound_end.retired_arena.is_none());
        let end = unsafe {
            bridge.with_post_ui_event_generation(
                subject,
                device,
                context,
                post_ui_setup(
                    chain,
                    &original,
                    LdrGainSetup {
                        gain: LdrGain::new(1.5).unwrap(),
                        program: Some(program),
                    },
                ),
                |g| {
                    let token = g.token();
                    let mut earlier: Option<PreparedStamp> = None;
                    for (serial, choice) in (1..=3).zip([
                        PresentationChoice::Off,
                        PresentationChoice::Gain,
                        PresentationChoice::Off,
                    ]) {
                        let expected = post_ui_pixels(context, &original, &patch, chart);
                        host_compositions += 1;
                        assert_eq!(chart_pixels(device, context, &original.texture), expected);
                        let active = choice == PresentationChoice::Gain;
                        let offer = post_ui_offer(chain, &original, token, serial);
                        if serial == 1 {
                            let foreign = EventFrame {
                                chain: &other_chain,
                                ..offer
                            };
                            assert!(matches!(
                                g.before_present(foreign, choice, |_| panic!(
                                    "foreign chain color callback"
                                )),
                                Err::<(PreparedStamp, ()), _>(BeforePresentError::<()>::Refused(
                                    EventError::WrongChain
                                ))
                            ));
                            assert!(g.pending().is_none() && g.last_prepared().is_none());
                            assert_eq!((g.issued_copies(), g.issued_draws()), (0, 0));
                        }
                        let (stamp, ()) = g
                            .before_present(offer, choice, |receipt| {
                                assert_eq!(
                                    (receipt.generation(), receipt.submission().get()),
                                    (token, serial)
                                );
                                assert_eq!(
                                    receipt.route(),
                                    if active {
                                        PresentationRoute::Gain
                                    } else {
                                        PresentationRoute::Original
                                    }
                                );
                                assert_eq!(
                                    identity(receipt.texture()) == identity(&original.texture),
                                    !active
                                );
                                let actual = chart_pixels(device, context, receipt.texture());
                                for (src, dst) in expected.iter().zip(&actual) {
                                    assert_eq!(src[3], dst[3]);
                                    for c in 0..3 {
                                        if active {
                                            assert!(
                                                dst[c].abs_diff(expected_gain(src[c], 1.5)) <= 1
                                            );
                                        } else {
                                            assert_eq!(dst[c], src[c]);
                                        }
                                    }
                                }
                                if active {
                                    // The actual post-composed UI code changes:
                                    // no claim of the separate PreHUD protection.
                                    assert_ne!(actual[(extent[0] + 1) as usize], POST_UI_PATCH);
                                }
                                assert_eq!(
                                    chart_pixels(device, context, &original.texture),
                                    expected
                                );
                                assert_eq!(&snapshot(context), before);
                                prepare_chart(device, context, chain, receipt.texture(), &actual);
                                host_copies += 1;
                                Ok::<_, ()>(())
                            })
                            .unwrap();
                        let count = u64::from(serial >= 2);
                        assert_eq!((g.issued_copies(), g.issued_draws()), (count, count));
                        assert_eq!(g.last_prepared(), Some(stamp.submission()));
                        assert_eq!(g.pending(), Some(stamp));
                        assert_eq!(g.last_notified(), earlier.map(PreparedStamp::submission));
                        // No second color preparation while the actual
                        // owner call is outstanding.
                        assert!(matches!(
                            g.before_present(offer, choice, |_| panic!(
                                "duplicate pending prepare"
                            )),
                            Err::<(PreparedStamp, ()), _>(BeforePresentError::<()>::Refused(
                                EventError::PendingPresent
                            ))
                        ));
                        // This actual native call is deliberately outside
                        // the color callback, before the separate notification.
                        let hr = owner_present(context, chain);
                        actual_present_statuses.push(hr.0);
                        if serial == 1 {
                            assert_eq!(
                                g.after_present(&other_chain, stamp, hr),
                                Err(EventError::WrongChain)
                            );
                        }
                        if let Some(old) = earlier {
                            assert_eq!(
                                g.after_present(chain, old, hr),
                                Err(EventError::WrongStamp)
                            );
                        }
                        assert_eq!(g.pending(), Some(stamp));
                        let post = g.after_present(chain, stamp, hr).unwrap();
                        assert_eq!(post.stamp, stamp);
                        assert_eq!(post.owner_reported_hresult, hr.0);
                        assert_eq!(
                            post.owner_reported_status,
                            if hr == S_OK {
                                OwnerReportedStatus::Ok
                            } else {
                                OwnerReportedStatus::Occluded
                            }
                        );
                        assert!(post.device_error.is_none());
                        assert_eq!(g.last_notified(), Some(stamp.submission()));
                        assert!(g.pending().is_none());
                        assert_eq!(
                            g.after_present(chain, stamp, hr),
                            Err(EventError::NoPendingPresent)
                        );
                        earlier = Some(stamp);
                        assert_eq!(&snapshot(context), before);
                    }
                    (g.issued_copies(), g.issued_draws())
                },
            )
        }
        .unwrap();
        assert!(!end.rejected_or_faulted);
        assert_eq!(end.retired_arena.unwrap().native_refs, 0);
        end
    };
    // Exact generation resources ended, no retained chain buffer reference.
    let extent = [3, 4];
    unsafe {
        chain
            .ResizeBuffers(
                0,
                extent[0],
                extent[1],
                DXGI_FORMAT_UNKNOWN,
                DXGI_SWAP_CHAIN_FLAG(0),
            )
            .unwrap()
    };
    let original = RtvColor::new(device, extent, chart);
    let resized = unsafe {
        bridge.with_post_ui_event_generation(
            subject,
            device,
            context,
            post_ui_setup(
                chain,
                &original,
                LdrGainSetup {
                    gain: LdrGain::new(1.0).unwrap(),
                    program: None,
                },
            ),
            |g| {
                let token = g.token();
                assert_ne!(token, first.token);
                assert!(matches!(
                    g.before_present(
                        post_ui_offer(chain, &original, first.token, 1),
                        PresentationChoice::Gain,
                        |_| panic!("old event generation")
                    ),
                    Err::<(PreparedStamp, ()), _>(BeforePresentError::<()>::Color(
                        PresentationFrameError::<()>::Rejected(PresentationError::Bridge(
                            BridgeError::StaleGeneration
                        ))
                    ))
                ));
                let expected = post_ui_pixels(context, &original, &patch, chart);
                host_compositions += 1;
                let (stamp, ()) = g
                    .before_present(
                        post_ui_offer(chain, &original, token, 1),
                        PresentationChoice::Gain,
                        |receipt| {
                            assert_eq!(receipt.route(), PresentationRoute::Original);
                            assert_eq!(identity(receipt.texture()), identity(&original.texture));
                            prepare_chart(device, context, chain, receipt.texture(), &expected);
                            host_copies += 1;
                            Ok::<_, ()>(())
                        },
                    )
                    .unwrap();
                let hr = owner_present(context, chain);
                actual_present_statuses.push(hr.0);
                assert_eq!(
                    g.after_present(chain, stamp, hr)
                        .unwrap()
                        .owner_reported_hresult,
                    hr.0
                );
                assert_eq!((g.issued_copies(), g.issued_draws()), (0, 0));
                // Explicit abandonment after preparing an actual owner-only
                // copy, without fabricating a native post-call receipt.
                let expected = post_ui_pixels(context, &original, &patch, chart);
                host_compositions += 1;
                let (cancel, ()) = g
                    .before_present(
                        post_ui_offer(chain, &original, token, 2),
                        PresentationChoice::Off,
                        |receipt| {
                            prepare_chart(device, context, chain, receipt.texture(), &expected);
                            host_copies += 1;
                            Ok::<_, ()>(())
                        },
                    )
                    .unwrap();
                g.cancel_before_present(chain, cancel).unwrap();
                assert_eq!(g.last_prepared(), Some(cancel.submission()));
                assert_eq!(g.last_notified(), Some(stamp.submission()));
                assert!(g.pending().is_none());
                assert_eq!((g.issued_copies(), g.issued_draws()), (0, 0));
                assert_eq!(&snapshot(context), before);
            },
        )
    }
    .unwrap();
    assert!(resized.rejected_or_faulted && resized.retired_arena.is_none());
    assert_eq!(
        (
            host_compositions,
            host_copies,
            actual_present_statuses.len()
        ),
        (7, 6, 5)
    );
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout,"OWNED_POST_UI_EVENTS_OK actual_owner_present_statuses={actual_present_statuses:?} native_copies={} native_draws={} host_post_ui_compositions={host_compositions} host_backbuffer_copies={host_copies} bound_destination_refusal=1 cancelled_without_present=1 applied_effects=0 game=0",first.value.0,first.value.1).unwrap();
    stdout.flush().unwrap();
}

fn direct_backbuffer_chart(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    chain: &IDXGISwapChain1,
    extent: [u32; 2],
    chart: &[[u8; 4]; 12],
) {
    // The host produces the complete actual backbuffer directly. There is
    // no separate source texture/consumer copy or pre-existing GGE output.
    assert_eq!(extent[0] * extent[1], chart.len() as u32);
    let back: ID3D11Texture2D = unsafe { chain.GetBuffer(0) }.unwrap();
    unsafe {
        context.UpdateSubresource(&back, 0, None, chart.as_ptr().cast(), extent[0] * 4, 0);
    }
    assert_eq!(chart_pixels(device, context, &back), *chart);
}

fn direct_backbuffer_offer(
    chain: &IDXGISwapChain1,
    extent: [u32; 2],
    generation: gge_gfx_d3d11::owned_color_bridge::ColorGenerationToken,
    serial: u64,
) -> BackbufferFrame<'_> {
    BackbufferFrame {
        chain,
        subject: Subject::OwnedSyntheticHost,
        generation,
        offer: HostOfferV1::owned_post_ui_srgb(
            extent,
            generation,
            NonZeroU64::new(serial).unwrap(),
        ),
    }
}

// Sequential inside the existing named native fixture, after all preceding
// generation scopes returned. Keep the actual current buffer producer,
// exact gain oracle and Present witness on the same cooperating owner thread.
#[inline(never)]
fn backbuffer_gain_witness(
    bridge: &mut OwnedColorBridge,
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    chain: &IDXGISwapChain1,
    program: &gge_shader_pack::VerifiedLdrGainProgram,
    chart: &[[u8; 4]; 12],
    before: &NativeState,
) {
    let subject = Subject::OwnedSyntheticHost;
    let extent = [3, 4]; // previous actual post-UI resize
    let chain_id = identity(chain);
    let other_window = Window::new();
    let other_chain = swapchain(device, other_window.0, layout(extent[0], extent[1]));
    assert_ne!(identity(&other_chain), chain_id);
    let mut actual_present_statuses = Vec::new();
    let first = unsafe {
        bridge.with_backbuffer_gain_generation(
            subject,
            device,
            context,
            BackbufferSetup {
                chain,
                extent,
                gain: LdrGainSetup {
                    gain: LdrGain::new(1.5).unwrap(),
                    program: Some(program),
                },
            },
            |g| {
                let token = g.token();
                let offer = |serial| direct_backbuffer_offer(chain, extent, token, serial);
                assert_eq!(
                    g.prepare(
                        direct_backbuffer_offer(&other_chain, extent, token, 1),
                        PresentationChoice::Gain,
                    ),
                    Err(BackbufferError::WrongChain)
                );
                assert!(g.last_prepared().is_none());
                assert_eq!(
                    (
                        g.issued_snapshot_copies(),
                        g.issued_draws(),
                        g.issued_copybacks()
                    ),
                    (0, 0, 0)
                );
                for (serial, choice) in [
                    (1, PresentationChoice::Off),
                    (2, PresentationChoice::Gain),
                    (3, PresentationChoice::Off),
                ] {
                    direct_backbuffer_chart(device, context, chain, extent, chart);
                    let receipt = g.prepare(offer(serial), choice).unwrap();
                    let active = choice == PresentationChoice::Gain;
                    let delta = u64::from(active);
                    assert_eq!(receipt.generation(), token);
                    assert_eq!(receipt.submission().get(), serial);
                    assert_eq!(
                        receipt.route(),
                        if active {
                            BackbufferRoute::GainCopybackIssued
                        } else {
                            BackbufferRoute::OriginalUntouched
                        }
                    );
                    assert_eq!(
                        (
                            receipt.snapshot_copies(),
                            receipt.draws(),
                            receipt.copybacks()
                        ),
                        (delta, delta, delta)
                    );
                    assert_eq!(g.last_prepared(), Some(receipt.submission()));
                    assert_eq!(&snapshot(context), before);
                    {
                        let back: ID3D11Texture2D = chain.GetBuffer(0).unwrap();
                        let actual = chart_pixels(device, context, &back);
                        assert_eq!(actual.len(), chart.len());
                        if active {
                            for (src, dst) in chart.iter().zip(&actual) {
                                assert_eq!(dst[3], src[3]);
                                for c in 0..3 {
                                    let expected = expected_gain(src[c], 1.5);
                                    assert!(dst[c].abs_diff(expected) <= 1);
                                    if expected == 0 || expected == 255 {
                                        assert_eq!(dst[c], expected);
                                    }
                                }
                            }
                            assert_ne!(actual.as_slice(), chart);
                        } else {
                            assert_eq!(actual.as_slice(), chart);
                        }
                    }
                    assert_eq!(&snapshot(context), before);
                    // Independent actual owner call, no GGE receipt claims
                    // Present success. All temporary actual buffer refs ended.
                    let hr = owner_present(context, chain);
                    assert_eq!(hr, S_OK);
                    device.GetDeviceRemovedReason().unwrap();
                    actual_present_statuses.push(hr.0);
                    assert_eq!(&snapshot(context), before);
                }
                assert_eq!(
                    (
                        g.issued_snapshot_copies(),
                        g.issued_draws(),
                        g.issued_copybacks()
                    ),
                    (1, 1, 1)
                );
                // Prove the actual bound current resource is refused before
                // either native copy, with no silent unbind or pixel change.
                direct_backbuffer_chart(device, context, chain, extent, chart);
                let back: ID3D11Texture2D = chain.GetBuffer(0).unwrap();
                let mut rtv = None;
                device
                    .CreateRenderTargetView(&back, None, Some(&mut rtv))
                    .unwrap();
                let rtv = rtv.unwrap();
                let mut prior: [Option<ID3D11RenderTargetView>; 8] = std::array::from_fn(|_| None);
                let mut depth = None;
                context.OMGetRenderTargets(Some(&mut prior), Some(&mut depth));
                context.OMSetRenderTargets(
                    Some(&[Some(rtv.clone())]),
                    None::<&ID3D11DepthStencilView>,
                );
                let bound = snapshot(context);
                assert_eq!(bound.rtvs[0], identity(&rtv).as_raw() as usize);
                assert!(matches!(
                    g.prepare(offer(4), PresentationChoice::Gain),
                    Err(BackbufferError::BeforeCopyback {
                        error: PresentationError::StillBound,
                        device_error: None
                    })
                ));
                assert_eq!(snapshot(context), bound);
                assert_eq!(g.last_prepared().unwrap().get(), 3);
                assert_eq!(
                    (
                        g.issued_snapshot_copies(),
                        g.issued_draws(),
                        g.issued_copybacks()
                    ),
                    (1, 1, 1)
                );
                context.OMSetRenderTargets(Some(&prior), depth.as_ref());
                assert_eq!(&snapshot(context), before);
                assert_eq!(chart_pixels(device, context, &back), *chart);
                // No owner Present on the failed attempt. Native refs and
                // the entire generation end before the actual resize.
            },
        )
    }
    .unwrap();
    assert!(first.rejected_or_faulted);
    let retired = first.retired_arena.unwrap();
    assert!(!retired.active);
    assert_eq!(
        (
            retired.allocations,
            retired.native_refs,
            retired.logical_bytes
        ),
        (0, 0, 0)
    );
    // Actual same-size positive resize on the exact same live owner chain.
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
    assert_eq!(identity(chain), chain_id);
    let resized = unsafe {
        bridge.with_backbuffer_gain_generation(
            subject,
            device,
            context,
            BackbufferSetup {
                chain,
                extent,
                gain: LdrGainSetup {
                    gain: LdrGain::new(1.0).unwrap(),
                    program: None,
                },
            },
            |g| {
                assert_ne!(g.token(), first.token);
                assert!(matches!(
                    g.prepare(
                        direct_backbuffer_offer(chain, extent, first.token, 1),
                        PresentationChoice::Gain
                    ),
                    Err(BackbufferError::BeforeCopyback {
                        error: PresentationError::Bridge(BridgeError::StaleGeneration),
                        device_error: None
                    })
                ));
                assert!(g.last_prepared().is_none());
                direct_backbuffer_chart(device, context, chain, extent, chart);
                let receipt = g
                    .prepare(
                        direct_backbuffer_offer(chain, extent, g.token(), 1),
                        PresentationChoice::Gain,
                    )
                    .unwrap();
                assert_eq!(receipt.route(), BackbufferRoute::OriginalUntouched);
                assert_eq!(
                    (
                        receipt.snapshot_copies(),
                        receipt.draws(),
                        receipt.copybacks()
                    ),
                    (0, 0, 0)
                );
                assert_eq!(
                    (
                        g.issued_snapshot_copies(),
                        g.issued_draws(),
                        g.issued_copybacks()
                    ),
                    (0, 0, 0)
                );
                {
                    let back: ID3D11Texture2D = chain.GetBuffer(0).unwrap();
                    assert_eq!(chart_pixels(device, context, &back), *chart);
                }
                assert_eq!(&snapshot(context), before);
                let hr = owner_present(context, chain);
                assert_eq!(hr, S_OK);
                device.GetDeviceRemovedReason().unwrap();
                actual_present_statuses.push(hr.0);
            },
        )
    }
    .unwrap();
    assert!(!resized.rejected_or_faulted && resized.retired_arena.is_none());
    assert_eq!(&snapshot(context), before);
    assert_eq!(actual_present_statuses.len(), 4);
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout, "OWNED_CURRENT_BACKBUFFER_GAIN_OK actual_owner_present_statuses={actual_present_statuses:?} snapshot_copies=1 gain_draws=1 copybacks=1 untouched=3 bound_refusal=1 same_size_resize=1 applied_effects=0 game=0").unwrap();
    stdout.flush().unwrap();
}
