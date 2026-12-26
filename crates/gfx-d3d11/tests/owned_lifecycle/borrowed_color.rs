//! An already-owned renderer supplies its current encoded color and consumes
//! the selected frame. Actual hidden swapchain; no game or display claim.
use super::*;
use gge_gfx_d3d11::{
    device_session::DeviceSession,
    graph_executor::GraphError,
    host_events::Subject,
    owned_color_bridge::{
        BridgeError, Choice, ColorFrame, ColorMeaning, FrameError, OwnedColorBridge, Setup,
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
