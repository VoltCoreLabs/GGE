#![cfg(all(windows, target_arch = "x86_64"))]

use gge_core::{frame_graph::*, transient_plan::*};
use gge_gfx_d3d11::transient_pool::{FrameKey, PoolError, RunError, TransientPool};
use std::{
    num::NonZeroU64,
    panic::{AssertUnwindSafe, catch_unwind},
};
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, IDXGIAdapter},
        },
    },
    core::{IUnknown, Interface},
};

const SDR: Shape = Shape {
    width: 2,
    height: 2,
    samples: 1,
    format: Format::Rgba8Unorm,
    domain: Domain::DisplayEncodedSrgb,
};
const WIDE: Shape = Shape { width: 3, ..SDR };

const fn res(id: u16, shape: Shape, storage: Storage) -> Resource {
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
const fn access(id: u16, shape: Shape, kind: AccessKind) -> Access {
    Access {
        resource: ResourceId(id),
        shape,
        kind,
    }
}
fn pass<'a>(id: u16, reads: &'a [Port], writes: &'a [Port]) -> Pass<'a> {
    Pass {
        id: PassId(id),
        name: "owned scratch fixture",
        reads,
        writes,
        after: &[],
        variants: Variants::ALL,
    }
}
fn v(n: u8) -> Variant {
    Variant::new(n).unwrap()
}
fn nz(n: u64) -> NonZeroU64 {
    NonZeroU64::new(n).unwrap()
}
fn key(generation: u64, submission: u64) -> FrameKey {
    FrameKey {
        generation: nz(generation),
        submission: nz(submission),
    }
}

fn graph() -> CheckedTransientPlan {
    let resources = [
        res(0, SDR, Storage::Input { backing: 10 }),
        res(1, SDR, Storage::Transient),
        res(2, SDR, Storage::Transient),
        res(3, SDR, Storage::Transient),
        res(4, WIDE, Storage::Transient),
        res(5, SDR, Storage::PreviousHistory { backing: 11 }),
        res(6, SDR, Storage::NextHistory),
        res(7, SDR, Storage::Retained),
        res(8, SDR, Storage::ExternalOutput { backing: 12 }),
    ];
    let i = [port(0, SDR)];
    let a = [port(1, SDR)];
    let b = [port(2, SDR)];
    let c = [port(3, SDR), port(5, SDR)];
    let d = [port(4, WIDE), port(8, SDR)];
    let e = [port(4, WIDE)];
    let f = [port(6, SDR), port(7, SDR)];
    let third = [port(3, SDR)];
    let passes = [
        pass(0, &i, &a),
        pass(1, &a, &b),
        pass(2, &b, &third),
        pass(3, &c, &d),
        pass(4, &e, &f),
    ];
    let exports = [ResourceId(6), ResourceId(7), ResourceId(8)];
    let compiled = compile(&resources, &passes, &exports, v(0)).unwrap();
    CheckedTransientPlan::new(&resources, &passes, &exports, v(0), &compiled).unwrap()
}

fn single(shape: Shape, enabled: bool) -> CheckedTransientPlan {
    let resources = [res(1, shape, Storage::Transient)];
    let a = [port(1, shape)];
    let passes = [Pass {
        variants: Variants::only(v(1)),
        ..pass(0, &[], &a)
    }];
    let variant = v(u8::from(enabled));
    let compiled = compile(&resources, &passes, &[], variant).unwrap();
    CheckedTransientPlan::new(&resources, &passes, &[], variant, &compiled).unwrap()
}

fn device() -> (ID3D11Device, ID3D11DeviceContext) {
    let (mut d, mut c) = (None, None);
    // SAFETY: fresh fixture-owned WARP, no window, game access or host device.
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            D3D_DRIVER_TYPE_WARP,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut d),
            None,
            Some(&mut c),
        )
    }
    .unwrap();
    (d.unwrap(), c.unwrap())
}

fn texture(d: &ID3D11Device, shape: Shape) -> ID3D11Texture2D {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: shape.width,
        Height: shape.height,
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
    };
    let mut t = None;
    unsafe { d.CreateTexture2D(&desc, None, Some(&mut t)) }.unwrap();
    t.unwrap()
}
fn rtv(d: &ID3D11Device, t: &ID3D11Texture2D) -> ID3D11RenderTargetView {
    let mut view = None;
    unsafe { d.CreateRenderTargetView(t, None, Some(&mut view)) }.unwrap();
    view.unwrap()
}
fn identity<T: Interface>(value: &T) -> usize {
    value.cast::<IUnknown>().unwrap().as_raw() as usize
}
fn om0(c: &ID3D11DeviceContext) -> usize {
    let mut rtvs = [None];
    unsafe { c.OMGetRenderTargets(Some(&mut rtvs), None) };
    rtvs[0].as_ref().map(identity).unwrap_or(0)
}

// Ordinary fixture diagnostics only: independent staging copies honor actual
// RowPitch. This helper is not part of the pool or the ordinary game/frame path.
fn pixels(d: &ID3D11Device, c: &ID3D11DeviceContext, t: &ID3D11Texture2D) -> Vec<u8> {
    unsafe {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        t.GetDesc(&mut desc);
        assert_eq!(desc.Format, DXGI_FORMAT_R8G8B8A8_UNORM);
        desc.BindFlags = 0;
        desc.Usage = D3D11_USAGE_STAGING;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut st = None;
        d.CreateTexture2D(&desc, None, Some(&mut st)).unwrap();
        let st = st.unwrap();
        c.CopyResource(&st, t);
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        c.Map(&st, 0, D3D11_MAP_READ, 0, Some(&mut map)).unwrap();
        let row = desc.Width as usize * 4;
        assert!(!map.pData.is_null() && map.RowPitch as usize >= row);
        let mut out = Vec::with_capacity(row * desc.Height as usize);
        for y in 0..desc.Height as usize {
            out.extend_from_slice(std::slice::from_raw_parts(
                map.pData.cast::<u8>().add(y * map.RowPitch as usize),
                row,
            ));
        }
        c.Unmap(&st, 0);
        out
    }
}
fn color(d: &ID3D11Device, c: &ID3D11DeviceContext, t: &ID3D11Texture2D, expected: [u8; 4]) {
    let bytes = pixels(d, c, t);
    let (texels, rem) = bytes.as_chunks::<4>();
    assert!(!texels.is_empty() && rem.is_empty());
    assert!(
        texels.iter().all(|p| *p == expected),
        "actual pixels: {bytes:?}"
    );
}

#[test]
fn warp_physical_slots_reuse_without_aliasing_live_or_external_resources() {
    let (d, c) = device();
    let (input, previous, next, retained, output, ambient) = (
        texture(&d, SDR),
        texture(&d, SDR),
        texture(&d, SDR),
        texture(&d, SDR),
        texture(&d, SDR),
        texture(&d, SDR),
    );
    let (input_rtv, previous_rtv, next_rtv, retained_rtv, ambient_rtv) = (
        rtv(&d, &input),
        rtv(&d, &previous),
        rtv(&d, &next),
        rtv(&d, &retained),
        rtv(&d, &ambient),
    );
    let external_ids = [&input, &previous, &next, &retained, &output, &ambient].map(identity);
    let plan = graph();
    assert_eq!(plan.slot_shapes(), [SDR, SDR, WIDE]);
    // SAFETY: all objects and calls belong to this fresh WARP fixture and
    // are serialized; no scratch view escapes its loan and clears/copies
    // completely write the destination in the declared producer pass.
    unsafe {
        c.ClearRenderTargetView(&previous_rtv, &[1., 0., 0., 1.]);
        c.ClearRenderTargetView(&ambient_rtv, &[1., 1., 1., 1.]);
        c.OMSetRenderTargets(
            Some(&[Some(ambient_rtv.clone())]),
            None::<&ID3D11DepthStencilView>,
        );
        let original_om = identity(&ambient_rtv);
        let mut pool = TransientPool::new(&d, &c, nz(9), plan.clone(), nz(256)).unwrap();
        // 4 logical scratch resources, 3 native physical allocations. The byte
        // count is a logical extent/format sum, not a physical VRAM measurement.
        assert_eq!(pool.slot_count(), 3);
        assert_eq!(pool.logical_bytes(), 56);
        assert_eq!(om0(&c), original_om);
        let ticket = pool.ticket();

        let other_pool = TransientPool::new(&d, &c, nz(9), plan, nz(256)).unwrap();
        let (_other_device, other_context) = device();
        assert!(matches!(
            pool.begin(other_pool.ticket(), &c, key(9, 1), true),
            Err(PoolError::ForeignTicket)
        ));
        assert!(matches!(
            pool.begin(ticket, &other_context, key(9, 1), true),
            Err(PoolError::ForeignContext)
        ));
        assert!(matches!(
            pool.begin(ticket, &c, key(8, 1), true),
            Err(PoolError::StaleGeneration)
        ));
        assert!(matches!(
            pool.begin(ticket, &c, key(9, 1), false),
            Err(PoolError::Inactive)
        ));
        assert_eq!(pool.slot_count(), 3);
        assert_eq!(om0(&c), original_om);
        color(&d, &c, &ambient, [255, 255, 255, 255]);
        drop(other_pool);

        let mut earlier = None;
        for submission in [1, 2] {
            let (poison, poison_code, new_color, new_code) = if submission == 1 {
                (
                    [1., 0., 1., 1.],
                    [255, 0, 255, 255],
                    [0., 1., 0., 1.],
                    [0, 255, 0, 255],
                )
            } else {
                (
                    [1., 1., 0., 1.],
                    [255, 255, 0, 255],
                    [0., 0., 1., 1.],
                    [0, 0, 255, 255],
                )
            };
            c.ClearRenderTargetView(&input_rtv, &poison);
            let mut ids = [0; 4];
            let mut frame = pool.begin(ticket, &c, key(9, submission), true).unwrap();
            let a = [access(1, SDR, AccessKind::Write)];
            let ab = [
                access(1, SDR, AccessKind::Read),
                access(2, SDR, AccessKind::Write),
            ];
            let bc = [
                access(2, SDR, AccessKind::Read),
                access(3, SDR, AccessKind::Write),
            ];
            let cd = [
                access(3, SDR, AccessKind::Read),
                access(4, WIDE, AccessKind::Write),
            ];
            let last = [access(4, WIDE, AccessKind::Read)];
            // Independent gates: skipped pass/incorrect descriptor/undeclared
            // import all refuse BEFORE invoking even a single fixture command.
            assert_eq!(
                frame.with_pass::<(), ()>(PassId(1), &ab, |_| panic!("skipped writer")),
                Err(RunError::Policy(PoolError::WrongPass))
            );
            assert_eq!(
                frame.with_pass::<(), ()>(
                    PassId(0),
                    &[access(1, WIDE, AccessKind::Write)],
                    |_| panic!("wrong descriptor")
                ),
                Err(RunError::Policy(PoolError::AccessMismatch))
            );
            assert_eq!(
                frame.with_pass::<(), ()>(
                    PassId(0),
                    &[access(0, SDR, AccessKind::Read), a[0]],
                    |_| panic!("import requested")
                ),
                Err(RunError::Policy(PoolError::AccessMismatch))
            );
            assert_eq!(om0(&c), original_om);

            frame
                .with_pass::<_, ()>(PassId(0), &a, |views| {
                    assert!(views.read(ResourceId(1)).is_none());
                    let w = views.write(ResourceId(1)).unwrap();
                    ids[0] = identity(w.texture);
                    assert_eq!(identity(&w.rtv.GetResource().unwrap()), ids[0]);
                    c.CopyResource(w.texture, &input);
                    Ok(())
                })
                .unwrap();
            frame
                .with_pass::<_, ()>(PassId(1), &ab, |views| {
                    let r = views.read(ResourceId(1)).unwrap();
                    let w = views.write(ResourceId(2)).unwrap();
                    ids[1] = identity(w.texture);
                    assert_eq!(identity(&r.srv.GetResource().unwrap()), ids[0]);
                    assert_ne!(ids[0], ids[1]); // inclusive same-pass overlap
                    color(&d, &c, r.texture, poison_code);
                    c.ClearRenderTargetView(w.rtv, &new_color);
                    Ok(())
                })
                .unwrap();
            frame
                .with_pass::<_, ()>(PassId(2), &bc, |views| {
                    assert!(views.read(ResourceId(1)).is_none()); // old logical owner
                    assert!(views.read(ResourceId(3)).is_none()); // not initialized yet
                    let r = views.read(ResourceId(2)).unwrap();
                    let w = views.write(ResourceId(3)).unwrap();
                    ids[2] = identity(w.texture);
                    assert_eq!(identity(&w.rtv.GetResource().unwrap()), ids[2]);
                    assert_eq!(ids[0], ids[2]); // real native backing reused
                    assert_eq!(ids[1], identity(r.texture));
                    c.CopyResource(w.texture, r.texture); // overwrite old poison
                    Ok(())
                })
                .unwrap();
            frame
                .with_pass::<_, ()>(PassId(3), &cd, |views| {
                    assert!(views.read(ResourceId(5)).is_none()); // history is outside pool
                    assert!(views.write(ResourceId(8)).is_none()); // external output outside pool
                    let r = views.read(ResourceId(3)).unwrap();
                    let w = views.write(ResourceId(4)).unwrap();
                    ids[3] = identity(w.texture);
                    assert_ne!(ids[3], ids[0]);
                    assert_ne!(ids[3], ids[1]); // dead B slot is free but wrong width
                    color(&d, &c, r.texture, new_code);
                    color(&d, &c, &previous, [255, 0, 0, 255]);
                    c.CopyResource(&output, r.texture);
                    c.ClearRenderTargetView(w.rtv, &[1., 0., 0., 1.]);
                    Ok(())
                })
                .unwrap();
            frame
                .with_pass::<_, ()>(PassId(4), &last, |views| {
                    assert!(views.write(ResourceId(6)).is_none());
                    assert!(views.write(ResourceId(7)).is_none());
                    color(
                        &d,
                        &c,
                        views.read(ResourceId(4)).unwrap().texture,
                        [255, 0, 0, 255],
                    );
                    c.ClearRenderTargetView(&next_rtv, &new_color);
                    c.ClearRenderTargetView(&retained_rtv, &[1., 0., 0., 1.]);
                    Ok(())
                })
                .unwrap();
            assert_eq!(
                frame.with_pass::<(), ()>(PassId(4), &last, |_| panic!("duplicate pass")),
                Err(RunError::Policy(PoolError::WrongPass))
            );
            frame.finish().unwrap();

            assert!(ids.iter().all(|id| !external_ids.contains(id)));
            if let Some(first) = earlier {
                assert_eq!(ids, first);
            }
            earlier = Some(ids);
            assert_eq!(pool.slot_count(), 3); // no per-frame growth
            assert_eq!(pool.logical_bytes(), 56);
            assert_eq!(om0(&c), original_om);
            color(&d, &c, &output, new_code);
            color(&d, &c, &next, new_code);
            color(&d, &c, &retained, [255, 0, 0, 255]);
            color(&d, &c, &input, poison_code);
            color(&d, &c, &previous, [255, 0, 0, 255]);
            color(&d, &c, &ambient, [255, 255, 255, 255]);
            assert!(matches!(
                pool.begin(ticket, &c, key(9, submission), true),
                Err(PoolError::StaleSubmission)
            ));
        }
        pool.retire();
        assert_eq!(pool.slot_count(), 0);
        assert_eq!(pool.logical_bytes(), 0);
        assert!(matches!(
            pool.begin(ticket, &c, key(9, 3), true),
            Err(PoolError::Retired)
        ));
        let mut replacement = TransientPool::new(&d, &c, nz(10), graph(), nz(256)).unwrap();
        assert!(matches!(
            replacement.begin(ticket, &c, key(10, 1), true),
            Err(PoolError::ForeignTicket)
        ));
        assert_eq!(om0(&c), original_om);
        c.OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
    }
}

#[test]
fn warp_empty_budget_and_unsupported_shapes_fail_closed() {
    let (d, c) = device();
    // SAFETY: same fresh owned WARP context; none of these calls bind resources.
    unsafe {
        let mut off = TransientPool::new(&d, &c, nz(2), single(SDR, false), nz(1)).unwrap();
        assert_eq!(off.slot_count(), 0);
        assert_eq!(off.logical_bytes(), 0);
        let ticket = off.ticket();
        assert!(matches!(
            off.begin(ticket, &c, key(2, 1), true),
            Err(PoolError::Inactive)
        ));
        assert!(matches!(
            TransientPool::new(&d, &c, nz(2), graph(), nz(55)),
            Err(PoolError::OverBudget)
        ));
        let msaa = Shape { samples: 4, ..SDR };
        assert!(
            matches!(TransientPool::new(&d, &c, nz(2), single(msaa, true), nz(256)), Err(PoolError::UnsupportedShape(s)) if s == msaa)
        );
        assert_eq!(om0(&c), 0);
    }
}

#[test]
fn warp_error_unwind_and_abandoned_frame_poison_until_recreation() {
    let (d, c) = device();
    let writer = [access(1, SDR, AccessKind::Write)];
    // SAFETY: this fixture owns the renderer. Error paths leave no bindings,
    // and no borrowed views or raw handles escape their pass loan.
    unsafe {
        for failure in 0..3 {
            let mut pool = TransientPool::new(&d, &c, nz(3), single(SDR, true), nz(16)).unwrap();
            let ticket = pool.ticket();
            let mut frame = pool.begin(ticket, &c, key(3, 1), true).unwrap();
            match failure {
                0 => {
                    let result = frame.with_pass(PassId(0), &writer, |views| {
                        c.ClearRenderTargetView(
                            views.write(ResourceId(1)).unwrap().rtv,
                            &[0., 0., 0., 1.],
                        );
                        Err::<(), _>("partial")
                    });
                    assert_eq!(result, Err(RunError::Callback("partial")));
                }
                1 => {
                    assert!(
                        catch_unwind(AssertUnwindSafe(|| {
                            let _ = frame.with_pass::<(), ()>(PassId(0), &writer, |_| {
                                panic!("fixture writer unwind")
                            });
                        }))
                        .is_err()
                    );
                }
                _ => {} // abandon an admitted frame before finishing it
            }
            if failure < 2 {
                assert_eq!(
                    frame.with_pass::<(), ()>(PassId(0), &writer, |_| panic!(
                        "poisoned frame callback"
                    )),
                    Err(RunError::Policy(PoolError::Poisoned))
                );
                assert_eq!(frame.finish(), Err(PoolError::Poisoned));
            } else {
                assert_eq!(frame.finish(), Err(PoolError::Incomplete));
            }
            assert!(matches!(
                pool.begin(ticket, &c, key(3, 2), true),
                Err(PoolError::Poisoned)
            ));
            pool.retire();
            assert_eq!(pool.slot_count(), 0);
            assert_eq!(om0(&c), 0);
        }
    }
}

#[test]
fn warp_abandoned_or_forgotten_frame_cannot_readmit_the_generation() {
    let (d, c) = device();
    let resources = [
        res(1, SDR, Storage::Transient),
        res(2, SDR, Storage::Transient),
    ];
    let a = [port(1, SDR)];
    let b = [port(2, SDR)];
    let after = [PassId(0)];
    let passes = [
        pass(0, &[], &a),
        Pass {
            after: &after,
            ..pass(1, &[], &b)
        },
    ];
    let compiled = compile(&resources, &passes, &[], v(0)).unwrap();
    let plan = CheckedTransientPlan::new(&resources, &passes, &[], v(0), &compiled).unwrap();
    assert_eq!(plan.slot_shapes(), [SDR]);
    let first = [access(1, SDR, AccessKind::Write)];
    let second = [access(2, SDR, AccessKind::Write)];
    let ambient = texture(&d, SDR);
    let ambient_rtv = rtv(&d, &ambient);

    // SAFETY: fresh serialized fixture. The successful writers below really
    // initialize the whole resource and keep no binding or cloned view.
    unsafe {
        c.ClearRenderTargetView(&ambient_rtv, &[1., 1., 1., 1.]);
        c.OMSetRenderTargets(
            Some(&[Some(ambient_rtv.clone())]),
            None::<&ID3D11DepthStencilView>,
        );
        let before = identity(&ambient_rtv);
        for abandon in 0..4 {
            let mut pool = TransientPool::new(&d, &c, nz(7), plan.clone(), nz(16)).unwrap();
            let ticket = pool.ticket();
            let mut frame = pool.begin(ticket, &c, key(7, 1), true).unwrap();
            if abandon >= 2 {
                frame
                    .with_pass::<_, ()>(PassId(0), &first, |views| {
                        let w = views.write(ResourceId(1)).unwrap();
                        c.ClearRenderTargetView(w.rtv, &[1., 0., 1., 1.]);
                        color(&d, &c, w.texture, [255, 0, 255, 255]);
                        Ok(())
                    })
                    .unwrap();
            }
            if abandon == 3 {
                frame
                    .with_pass::<_, ()>(PassId(1), &second, |views| {
                        let w = views.write(ResourceId(2)).unwrap();
                        c.ClearRenderTargetView(w.rtv, &[0., 1., 0., 1.]);
                        color(&d, &c, w.texture, [0, 255, 0, 255]);
                        Ok(())
                    })
                    .unwrap();
            }
            // Direct abandon, forgotten before any pass, forgotten after a
            // successful partial graph, forgotten after all callbacks but
            // without finish. The latter three suppress Drop altogether.
            if abandon == 0 {
                drop(frame);
            } else {
                std::mem::forget(frame);
            }
            assert!(matches!(
                pool.begin(ticket, &c, key(7, 2), true),
                Err(PoolError::Poisoned)
            ));
            assert_eq!(pool.slot_count(), 1);
            assert_eq!(pool.logical_bytes(), 16);
            assert_eq!(om0(&c), before);
            color(&d, &c, &ambient, [255, 255, 255, 255]);
            pool.retire();
            assert_eq!(pool.slot_count(), 0);
        }
        c.OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
    }
}
