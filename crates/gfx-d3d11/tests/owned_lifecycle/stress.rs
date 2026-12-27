//! Finite, genuine owned lifecycle repetition. No external host, game, fake
//! device removal, presentation/FPS, or driver-wide memory/leak assertion.
use super::*;
use gge_gfx_d3d11::{owned_lifecycle::Generation, resources::Ticket};
use std::{
    io::Write,
    time::{Duration, Instant},
};

const DEVICE_SESSIONS: usize = 4;
const LAYOUTS_PER_DEVICE: usize = 5;
const FRAMES_PER_LAYOUT: usize = 5;
const LIMIT: Duration = Duration::from_secs(120);
const EXTENTS: [[u32; 2]; LAYOUTS_PER_DEVICE] = [[4, 3], [4, 3], [7, 5], [6, 4], [6, 4]];

#[derive(Default)]
struct Counts {
    devices: usize,
    actual_resizes: usize,
    same_extent_resizes: usize,
    zero_suspensions: usize,
    retired_layouts: usize,
    stale_effect_refusals: usize,
    foreign_effect_refusals: usize,
    submitted: usize,
    off: usize,
    on: usize,
    draws: u64,
    consumed_replay_refusals: usize,
}
struct Prior {
    generation: Generation,
    ticket: Ticket,
    original: ID3D11Texture2D,
    // Deliberate independent witness, retained only until next real generation.
    // Not an arena-owned ref and not claimed to be destroyed at lease expiry.
    device_identity: IUnknown,
    original_color: [u8; 4],
}
fn deadline(start: Instant) {
    // Cooperative test bound between actual native operations. A driver stuck
    // inside an API call still requires the ordinary test process/CI watchdog.
    assert!(
        start.elapsed() < LIMIT,
        "bounded owned native stress deadline exceeded"
    );
}
fn set_client(window: &Window, extent: [u32; 2]) {
    // SAFETY: this test owns a hidden undecorated HWND on this thread. No
    // visibility, activation, input, window discovery or z-order changes.
    unsafe {
        SetWindowPos(
            window.0,
            None,
            0,
            0,
            extent[0] as i32,
            extent[1] as i32,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
        .unwrap();
        let mut rect = RECT::default();
        GetClientRect(window.0, &mut rect).unwrap();
        assert_eq!(
            [rect.left, rect.top, rect.right, rect.bottom],
            [0, 0, extent[0] as i32, extent[1] as i32]
        );
    }
}
fn actual_extent(chain: &IDXGISwapChain1) -> [u32; 2] {
    let desc = unsafe { chain.GetDesc1() }.unwrap();
    assert_eq!(desc.Format, DXGI_FORMAT_R8G8B8A8_UNORM);
    [desc.Width, desc.Height]
}
fn assert_backbuffer_pixels(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    chain: &IDXGISwapChain1,
    extent: [u32; 2],
    color: [u8; 4],
) {
    let back: ID3D11Texture2D = unsafe { chain.GetBuffer(0) }.unwrap();
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { back.GetDesc(&mut desc) };
    assert_eq!([desc.Width, desc.Height], extent);
    pixels(device, ctx, &back, color);
    // Actual temporary backbuffer and staging refs drop before the next resize.
}
fn original_color(ordinal: usize) -> [u8; 4] {
    // Both R/G swap directions and repeated different frames; every ON result
    // differs from original, making accidental original export visible.
    [
        [255, 0, 0, 255],
        [0, 255, 255, 255],
        [255, 0, 255, 255],
        [0, 255, 0, 255],
    ][ordinal % 4]
}
fn as_float(color: [u8; 4]) -> [f32; 4] {
    color.map(|c| f32::from(c) / 255.)
}

#[test]
fn actual_owned_warp_repeated_resize_recipe_switch_and_retirement_stress() {
    run(Driver::Warp);
}

#[test]
#[ignore = "requires an explicitly requested physical D3D11 FL11.0/11.1 hardware device"]
fn actual_owned_hardware_repeated_resize_recipe_switch_and_retirement_stress() {
    run(Driver::Hardware);
}

fn run(driver: Driver) {
    let start = Instant::now();
    let mut owner = OwnedLifecycle::new().unwrap();
    let mut counts = Counts::default();
    let mut prior: Option<Prior> = None;
    let mut adapters = [None; DEVICE_SESSIONS];
    for adapter_witness in &mut adapters {
        deadline(start);
        let host = Window::new();
        let mut chain: Option<IDXGISwapChain1> = None;
        let mut sentinel: Option<NativeState> = None;
        let mut state = owner.start(driver, budget()).unwrap();
        assert_eq!(owner.phase(), Phase::Active);
        assert!(owner.generation().is_none());
        if let Some(old) = prior.as_ref() {
            assert!(state.device_generation() > old.generation.state().device_generation());
            assert!(matches!(
                owner.check_health(old.generation.state()),
                Err(LifecycleError::StaleState)
            ));
        }
        counts.devices += 1;
        for (index, extent) in EXTENTS.into_iter().enumerate() {
            deadline(start);
            let current_layout = layout(extent[0], extent[1]);
            let generation = owner
                .configure(state, current_layout, &[output_desc(current_layout)])
                .unwrap();
            assert_eq!(owner.generation(), Some(generation));
            if let Some(old) = prior.as_ref() {
                // Repeated same dimensions never re-admit old arena/layout tickets.
                assert_ne!(generation.epoch(), old.generation.epoch());
                if generation.epoch().device_generation == old.generation.epoch().device_generation
                {
                    assert!(
                        generation.epoch().resource_generation
                            > old.generation.epoch().resource_generation
                    );
                }
                assert!(matches!(
                    owner.with_generation(old.generation, |_| panic!("old generation callback")),
                    Err(LifecycleError::StaleGeneration)
                ));
                assert!(matches!(
                    owner.suspend_layout(old.generation.state()),
                    Err(LifecycleError::StaleState)
                ));
                assert_eq!(owner.generation(), Some(generation));
            }
            // Exactly one owned generation lease and one checked graph setup;
            // every frame below really writes the current private original.
            let ended=owner.with_generation(generation,|lease|graph(lease,|g|{
                let (device,ctx)=(g.device().clone(),g.context().clone());
                let device_id=identity(&device);
                if let Some(old)=prior.as_ref(){
                    if index==0 {assert_ne!(device_id,old.device_identity);}else{assert_eq!(device_id,old.device_identity);}
                    assert_ne!(identity(g.original_texture()),identity(&old.original));
                }
                if index==0 {
                    assert!(chain.is_none()&&sentinel.is_none());
                    // Initial native buffers exist before the first genuine
                    // ResizeBuffers, including the same-extent witness.
                    let (new_chain,witness)=swapchain_for_driver(&device,host.0,layout(4,3),driver);
                    chain=Some(new_chain);
                    *adapter_witness=Some(witness);
                    sentinel=Some(set_sentinel(&device,&ctx));
                }
                let chain=chain.as_ref().unwrap();
                let sentinel=sentinel.as_ref().unwrap();
                assert_eq!(&snapshot(&ctx),sentinel);
                let old_extent=actual_extent(chain);
                // Real client extent update (nonzero) and actual native buffer
                // resize; never hold a backbuffer/view across this operation.
                set_client(&host,extent);
                unsafe{chain.ResizeBuffers(0,extent[0],extent[1],DXGI_FORMAT_UNKNOWN,DXGI_SWAP_CHAIN_FLAG(0))}.unwrap();
                assert_eq!(actual_extent(chain),extent);
                assert_eq!(&snapshot(&ctx),sentinel);
                counts.actual_resizes+=1;
                if old_extent==extent{counts.same_extent_resizes+=1;}
                let stats=g.stats();
                assert!(stats.active);
                assert_eq!((stats.allocations,stats.native_refs,stats.logical_bytes),(2,6,u64::from(extent[0])*u64::from(extent[1])*8));
                let ticket=g.effect_ticket(0).unwrap();
                let current=[ArenaBinding{id:OUTPUT,ticket}];
                let original_id=identity(g.original_texture());
                let mut submission=1u64;
                if let Some(old)=prior.as_ref(){
                    // Make exact actual native target/original bytes before the
                    // negative. Stale/foreign admission must do no optional draw
                    // or invoke the receipt consumer, preserve actual bindings.
                    let poison=[255,0,255,255];
                    produce(g,submission,as_float(poison));
                    copy_to_backbuffer(&device,&ctx,chain,g.original_texture(),extent,poison);
                    let obsolete=[ArenaBinding{id:OUTPUT,ticket:old.ticket}];
                    let refused=unsafe{g.run_frame(submission,RenderChoice::On{plan:ON,bindings:&obsolete},|_|panic!("old arena ticket exported"))};
                    let expected=if index==0 {counts.foreign_effect_refusals+=1;ArenaError::ForeignTicket}else{counts.stale_effect_refusals+=1;ArenaError::StaleTicket};
                    assert!(matches!(refused,Err(LifecycleError::Arena(error)) if error==expected));
                    assert_eq!((g.issued_draws(),g.issued_dispatches()),(0,0));
                    assert_eq!(&snapshot(&ctx),sentinel);
                    assert_backbuffer_pixels(&device,&ctx,chain,extent,poison);
                    pixels(&device,&ctx,g.original_texture(),poison);
                    // Same actual device can still read the deliberately retained
                    // previous COM clone, which is not an admitted current view.
                    if index!=0{pixels(&device,&ctx,&old.original,old.original_color);}
                    submission+=1;
                }
                let mut local_draws=0;
                let mut last_color=[0;4];
                // Canonical identity values only; no extra retained COM references.
                // The exact current arena owns both export backings/views throughout
                // this generation; identity is never compared across retired layouts.
                let mut off_export_ids=None;
                let mut on_export_ids=None;
                for _ in 0..FRAMES_PER_LAYOUT {
                    deadline(start);
                    let global=counts.submitted;
                    let enabled=global%2==1;
                    let original=original_color(global);
                    let expected=if enabled{[original[1],original[0],original[2],original[3]]}else{original};
                    assert_ne!(original[0],original[1]);
                    produce(g,submission,as_float(original));
                    let choice=if enabled{RenderChoice::On{plan:ON,bindings:&current}}else{RenderChoice::Off};
                    unsafe{g.run_frame(submission,choice,|receipt|{
                        assert_eq!(receipt.logical().epoch(),generation.epoch());
                        assert_eq!(receipt.logical().submission(),submission);
                        assert_eq!(receipt.logical().plan(),if enabled{ON}else{OFF});
                        assert_eq!(receipt.logical().bypass(),!enabled);
                        assert_eq!(receipt.exports().len(),1);
                        let export=receipt.exports().next().unwrap();
                        assert_eq!(export.receipt().submission(),submission);
                        assert_eq!(export.receipt().origin(),if enabled{ExportOrigin::DeclaredWrite}else{ExportOrigin::OriginalInput});
                        let selected_id=identity(export.texture());
                        assert_eq!(selected_id==original_id,!enabled);
                        let ids=(selected_id.as_raw() as usize,identity(export.srv()).as_raw() as usize);
                        let stable=if enabled{&mut on_export_ids}else{&mut off_export_ids};
                        assert_eq!(*stable.get_or_insert(ids),ids);
                        // Actual native selected image and actual hidden backbuffer
                        // contents, full readback outside graph guard. Never Present.
                        pixels(&device,&ctx,export.texture(),expected);
                        copy_to_backbuffer(&device,&ctx,chain,export.texture(),extent,expected);
                        ctx.Flush();
                        device.GetDeviceRemovedReason().unwrap();
                    })}.unwrap();
                    pixels(&device,&ctx,g.original_texture(),original);
                    assert_eq!(&snapshot(&ctx),sentinel);
                    assert_eq!(g.stats(),stats,"fixed generation arena drift");
                    local_draws+=u64::from(enabled);
                    assert_eq!((g.issued_draws(),g.issued_dispatches()),(local_draws,0));
                    assert!(matches!(unsafe{g.run_frame(submission,RenderChoice::Off,|_|panic!("consumed native stamp replay"))},Err(LifecycleError::MissingProducedFrame)));
                    assert_eq!((g.issued_draws(),g.issued_dispatches()),(local_draws,0));
                    counts.consumed_replay_refusals+=1;
                    counts.submitted+=1;
                    if enabled{counts.on+=1;}else{counts.off+=1;}
                    last_color=original;
                    submission+=1;
                }
                counts.draws+=local_draws;
                Prior{generation,ticket,original:g.original_texture().clone(),device_identity:device_id,original_color:last_color}
            })).unwrap();
            assert!(ended.fault.is_none());
            assert!(!ended.retired_arena.active);
            assert_eq!(
                (
                    ended.retired_arena.allocations,
                    ended.retired_arena.native_refs,
                    ended.retired_arena.logical_bytes
                ),
                (0, 0, 0)
            );
            counts.retired_layouts += 1;
            prior = Some(ended.value);
            state = ended.next_state.unwrap();
            assert!(state.revision() > generation.state().revision());
            assert_eq!(owner.state(), Some(state));
            assert!(owner.generation().is_none());
            assert_eq!(
                owner.check_health(state).unwrap(),
                NativeOutcome::Forward(S_OK)
            );
            assert!(matches!(
                owner.with_generation(generation, |_| panic!("retired layout callback")),
                Err(LifecycleError::StaleGeneration)
            ));
            if index == 2 {
                // Actual zero hidden client and explicit zero-layout owner
                // suspension. Zero is NOT passed to ResizeBuffers (auto-size).
                let before = state;
                let native_before = actual_extent(chain.as_ref().unwrap());
                set_client(&host, [0, 0]);
                assert!(Layout::new(0, 0, TextureFormat::Rgba8Unorm).is_none());
                state = owner.suspend_layout(before).unwrap();
                assert!(state.revision() > before.revision());
                assert!(owner.generation().is_none());
                assert_eq!(actual_extent(chain.as_ref().unwrap()), native_before);
                assert!(matches!(
                    owner.configure(before, current_layout, &[]),
                    Err(LifecycleError::StaleState)
                ));
                assert_eq!(owner.state(), Some(state));
                assert_eq!(
                    owner.check_health(state).unwrap(),
                    NativeOutcome::Forward(S_OK)
                );
                counts.zero_suspensions += 1;
                // Explicit nonzero hidden client restore; next iteration does
                // the one actual native ResizeBuffers for its new generation.
                set_client(&host, extent);
            }
        }
        // Drop the exact owned DXGI chain before destroying this hidden window.
        drop(chain.take());
        owner.suspend_device(state).unwrap();
        assert_eq!(owner.phase(), Phase::Suspended);
        assert!(owner.state().is_none() && owner.generation().is_none());
        assert!(matches!(
            owner.check_health(state),
            Err(LifecycleError::StaleState)
        ));
        // Explicit new device on next loop, never an invented DXGI loss or TDR.
    }
    deadline(start);
    drop(prior);
    owner.shutdown();
    assert_eq!(owner.phase(), Phase::Shutdown);
    assert!(owner.state().is_none() && owner.generation().is_none());
    assert!(matches!(
        owner.start(driver, budget()),
        Err(LifecycleError::State(StateError::ShutDown))
    ));
    assert_eq!(counts.devices, 4);
    assert_eq!(counts.actual_resizes, 20);
    assert_eq!(counts.same_extent_resizes, 12);
    assert_eq!(counts.zero_suspensions, 4);
    assert_eq!(counts.retired_layouts, 20);
    assert_eq!(counts.stale_effect_refusals, 16);
    assert_eq!(counts.foreign_effect_refusals, 3);
    assert_eq!(counts.submitted, 100);
    assert_eq!((counts.off, counts.on, counts.draws), (50, 50, 50));
    assert_eq!(counts.consumed_replay_refusals, 100);
    // Actual successful native witness counts, direct locked stdout even under
    // ordinary CI libtest capture. Not measured FPS, VRAM or leak data.
    let mut stdout = std::io::stdout().lock();
    let driver_label = match driver {
        Driver::Warp => "warp",
        Driver::Hardware => "hardware",
    };
    for (index, witness) in adapters.into_iter().enumerate() {
        let witness = witness.expect("actual qualified adapter for every completed device");
        if driver == Driver::Hardware {
            writeln!(
                stdout,
                "owned_lifecycle_stress_adapter driver=hardware device_ordinal={} feature_level={} vendor_id={:04x} device_id={:04x} software={}",
                index + 1,
                witness.feature_level,
                witness.vendor_id,
                witness.device_id,
                witness.software
            )
            .unwrap();
        }
    }
    writeln!(stdout,"owned_lifecycle_stress driver={} devices={} resize_buffers={} same_extent={} zero_suspends={} retired_arenas={} stale_effect_refused={} foreign_effect_refused={} submissions={} off={} on={} actual_draws={} consumed_stamp_refused={} pixels_state=verified owner_ref_counts=retired presentation=not_attempted",driver_label,counts.devices,counts.actual_resizes,counts.same_extent_resizes,counts.zero_suspensions,counts.retired_layouts,counts.stale_effect_refusals,counts.foreign_effect_refusals,counts.submitted,counts.off,counts.on,counts.draws,counts.consumed_replay_refusals).unwrap();
    stdout.flush().unwrap();
}
