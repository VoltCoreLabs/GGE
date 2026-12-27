//! Explicit, short standalone laboratory recorder. No runtime connection, disk,
//! game, swapchain, performance comparison or effect-application authority.
use crate::{
    adapter::OwnedRecorder,
    g01::G01,
    recorder::{Error, Pass, RecordStatus},
};
use gge_ipc::diagnostics::{
    Backend, LabReport, RuntimeReport, RuntimeUnavailable, SkipReason, export_json,
};
use gge_presets::EffectId;
use gge_profiler::{
    owned_budget::{
        MemoryAdapterKind, OwnedVideoMemory, SegmentRead, VideoMemoryUnavailable,
        sample_owned_video_memory,
    },
    report::Backend as ProfilerBackend,
};
use serde_json::{Value, json};
use std::{
    num::NonZeroU64,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::HMODULE,
    Graphics::{Direct3D::*, Direct3D11::*, Dxgi::IDXGIAdapter},
};

const G01_RESET_PIPELINE: Pass = Pass {
    effect: EffectId::G01,
    ordinal: 0,
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn device(warp: bool) -> Result<(ID3D11Device, ID3D11DeviceContext, Backend)> {
    let (mut device, mut context) = (None, None);
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            if warp {
                D3D_DRIVER_TYPE_WARP
            } else {
                D3D_DRIVER_TYPE_HARDWARE
            },
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .map_err(Error::from)?;
    }
    Ok((
        device.ok_or("missing actual D3D11 device")?,
        context.ok_or("missing actual immediate context")?,
        if warp {
            Backend::Warp
        } else {
            Backend::Hardware
        },
    ))
}

/// Explicit teardown-only bounded collection, outside render/submit. Nothing in
/// the adapter polls in a loop or waits. A deadline never yields fake ticks.
fn drain(recorder: &mut OwnedRecorder<'_>) -> Result<bool> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while recorder.pending_count() != 0 && Instant::now() < deadline {
        recorder.poll_once()?;
        if recorder.pending_count() != 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    Ok(recorder.pending_count() == 0)
}
fn report_json(lab: &LabReport) -> Result<Vec<u8>> {
    Ok(export_json(
        &RuntimeReport::unavailable(RuntimeUnavailable::NotRead),
        lab,
        None,
    )?)
}

pub(super) fn run(warp: bool) -> Result<Vec<u8>> {
    run_inner(warp, false).map(|(report, _)| report)
}

/// Separate explicit receipt, not the existing importable diagnostics JSON.
pub(super) fn run_memory(warp: bool) -> Result<Vec<u8>> {
    let (_, memory) = run_inner(warp, true)?;
    memory_json(
        if warp {
            Backend::Warp
        } else {
            Backend::Hardware
        },
        memory.ok_or("explicit video memory observation missing")?,
    )
}

fn segment_json(segment: SegmentRead) -> Value {
    match segment {
        SegmentRead::Reported(info) => json!({
            "status": "reported",
            "budget_bytes": info.budget_bytes.get().to_string(),
            "current_usage_bytes": info.current_usage_bytes.to_string(),
            "available_for_reservation_bytes": info.available_for_reservation_bytes.to_string(),
            "current_reservation_bytes": info.current_reservation_bytes.to_string(),
        }),
        SegmentRead::UnavailableNative(hr) => json!({
            "status": "unavailable", "reason": "native_query_failed", "native_hresult": hr,
        }),
        SegmentRead::UnavailableZeroBudget => json!({
            "status": "unavailable", "reason": "zero_budget",
        }),
    }
}
fn memory_json(requested: Backend, memory: OwnedVideoMemory) -> Result<Vec<u8>> {
    let observation = match memory {
        OwnedVideoMemory::Hardware { local, non_local } => json!({
            "status": "hardware_segments",
            "observed_adapter": "hardware",
            "local": segment_json(local),
            "non_local": segment_json(non_local),
        }),
        OwnedVideoMemory::Unavailable {
            observed_adapter,
            reason,
        } => {
            let adapter = observed_adapter.map(|kind| match kind {
                MemoryAdapterKind::Hardware => "hardware",
                MemoryAdapterKind::Software => "software",
            });
            let reason = match reason {
                VideoMemoryUnavailable::DeviceRemoved(hr) => json!({
                    "kind": "device_removed", "native_hresult": hr,
                }),
                VideoMemoryUnavailable::AdapterIdentityNative(hr) => json!({
                    "kind": "adapter_identity_failed", "native_hresult": hr,
                }),
                VideoMemoryUnavailable::BackendMismatch => json!({ "kind": "backend_mismatch" }),
                VideoMemoryUnavailable::SoftwareAdapter => json!({ "kind": "software_adapter" }),
                VideoMemoryUnavailable::Adapter3Unavailable(hr) => json!({
                    "kind": "adapter3_unavailable", "native_hresult": hr,
                }),
            };
            json!({
                "status": "unavailable",
                "observed_adapter": adapter,
                "reason": reason,
            })
        }
    };
    // Decimal strings preserve every native u64 byte exactly in JSON readers;
    // no total, percentage, inferred VRAM, FPS or game/physical-memory field.
    Ok(serde_json::to_vec(&json!({
        "schema": "owned_video_memory_v1",
        "scope": "owned_d3d11_process_node0",
        "producer": "owned_g01_diagnostic",
        "sample_boundary": "after_owned_submissions_and_bounded_profile_collection",
        "requested_driver": requested,
        "observation": observation,
    }))?)
}

fn run_inner(warp: bool, video_memory: bool) -> Result<(Vec<u8>, Option<OwnedVideoMemory>)> {
    let (device, context, backend) = device(warp)?;
    let pipeline = G01::new(&device)?;
    // SAFETY: sole owner of private immediate context; one sequential complete
    // G01 reset-mode pipeline per actual offscreen frame, no overlapping budget
    // or other disjoint queries. No game/foreign app state.
    let mut recorder = unsafe {
        OwnedRecorder::new(
            &context,
            NonZeroU64::MIN,
            backend,
            &[G01_RESET_PIPELINE],
            2,
            8,
        )
    }?;
    // Submit 3 actual frames before polling so the finite 2-slot ring has an
    // honest full-slot skip witness on a query-capable backend.
    for index in 0..3 {
        let ticket = recorder.begin(index)?;
        let (rendered, _status) =
            recorder.record(ticket, G01_RESET_PIPELINE, |ctx| pipeline.render(ctx))?;
        if let Err(error) = rendered {
            recorder.abandon(ticket)?;
            return Err(Error::from(error).into());
        }
        assert_eq!(recorder.submit_offscreen(ticket)?.ticket, ticket);
    }
    #[cfg(test)]
    // Independently read the actual timed pipeline's output only after all
    // three owner submissions (including the real full-slot skip witness).
    // No fresh unmeasured replacement draw, no readback inside an interval.
    pipeline.verify_pixels(&device, &context);
    // Explicit no-dispatch lane for a real baseline-only offscreen submission.
    // No claim that a GGE effect executed in this frame.
    let disabled = recorder.begin(3)?;
    assert_eq!(
        recorder.skip(disabled, G01_RESET_PIPELINE, SkipReason::EffectDisabled)?,
        RecordStatus::Skipped(SkipReason::EffectDisabled)
    );
    // Baseline work is actual offscreen G01-independent input/target clear;
    // no timestamp bracket, no G01 effect label.
    // The disabled frame must still have real private submission work.
    pipeline.baseline(&context);
    assert_eq!(recorder.submit_offscreen(disabled)?.ticket, disabled);
    let completed = drain(&mut recorder)?;
    let report = if completed {
        recorder.report()?
    } else {
        recorder.retire_after_timeout()?
    };
    // One explicit control/reporting-path observation after the existing
    // owner submissions and collection, while the actual device and its
    // pipeline resources still live. No new query in a measured callback,
    // loop, wait, allocation attribution or change to the original report.
    let memory = video_memory.then(|| {
        let requested = match backend {
            Backend::Hardware => ProfilerBackend::Hardware,
            Backend::Warp => ProfilerBackend::Warp,
        };
        // SAFETY: this is the same actual private device used in the above
        // canonical owned immediate-context recorder, on the same thread.
        unsafe { sample_owned_video_memory(&device, requested) }
    });
    Ok((report_json(&report)?, memory))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::Cell,
        panic::{AssertUnwindSafe, catch_unwind},
    };

    fn json(bytes: &[u8]) -> serde_json::Value {
        serde_json::from_slice(bytes).unwrap()
    }
    fn rows(value: &serde_json::Value) -> &[serde_json::Value] {
        value["lab"]["observation"]["raw_samples"]
            .as_array()
            .unwrap()
    }
    #[test]
    fn actual_warp_g01_owned_example_reports_raw_queries_and_full_ring_without_fake_metrics() {
        let (bytes, memory) = run_inner(true, true).unwrap();
        let memory = memory.expect("explicit actual owned WARP memory observation");
        assert_eq!(
            memory,
            OwnedVideoMemory::Unavailable {
                observed_adapter: Some(MemoryAdapterKind::Software),
                reason: VideoMemoryUnavailable::SoftwareAdapter,
            }
        );
        assert_eq!(
            json(&memory_json(Backend::Warp, memory).unwrap()),
            serde_json::json!({
                "schema": "owned_video_memory_v1",
                "scope": "owned_d3d11_process_node0",
                "producer": "owned_g01_diagnostic",
                "sample_boundary": "after_owned_submissions_and_bounded_profile_collection",
                "requested_driver": "warp",
                "observation": {
                    "status": "unavailable",
                    "observed_adapter": "software",
                    "reason": { "kind": "software_adapter" },
                },
            })
        );
        // Exact actual native producer output, not synthetic parser fixture.
        let imported = gge_ipc::diagnostics::ImportedLabReport::parse_stdout(&bytes).unwrap();
        assert_eq!(imported.canonical_bytes(), bytes);
        assert_eq!(imported.adapter().unwrap().backend, Backend::Warp);
        assert_eq!(imported.samples().len(), 4);
        assert!(imported.counts()[0].valid > 0);
        assert_eq!(imported.counts()[0].skipped, 2);
        assert!(
            imported.samples()[2..]
                .iter()
                .all(|row| row.elapsed_ns.is_none())
        );
        let value = json(&bytes);
        let observation = &value["lab"]["observation"];
        assert_eq!(value["runtime"]["status"], "unavailable");
        assert_eq!(value["runtime"]["reason"], "not_read");
        assert_eq!(value["game"]["fps"], "unavailable");
        assert_eq!(observation["adapter"]["backend"], "warp");
        assert_eq!(observation["adapter"]["software_adapter"], true);
        assert_eq!(observation["linked_to_runtime_session"], false);
        assert_eq!(observation["is_performance_benchmark"], false);
        let rows = rows(&value);
        assert_eq!(rows.len(), 4);
        for (i, row) in rows.iter().enumerate() {
            assert_eq!(row["effect"], "G01");
            assert_eq!(row["frame_index"], i.to_string());
            assert_eq!(row["pass_index"], 0);
        }
        let mut valid = 0;
        for row in &rows[..2] {
            let outcome = &row["outcome"];
            match outcome["status"].as_str().unwrap() {
                "interval" => {
                    valid += 1;
                    let integer = |key| outcome[key].as_str().unwrap().parse::<u64>().unwrap();
                    let (first, last, frequency) = (
                        integer("start_tick"),
                        integer("end_tick"),
                        integer("frequency_hz"),
                    );
                    assert!(last >= first && frequency > 0);
                    assert_eq!(
                        outcome["elapsed_ns"],
                        ((u128::from(last - first) * 1_000_000_000) / u128::from(frequency))
                            .to_string()
                    );
                }
                "discarded" => assert_eq!(outcome["reason"], "clock_disjoint"),
                status => panic!(
                    "actual WARP query did not yield a calibrated/disjoint receipt: {status}, {outcome:?}"
                ),
            }
        }
        assert!(
            valid > 0,
            "required actual calibrated WARP query interval unavailable"
        );
        assert_eq!(rows[2]["outcome"]["status"], "skipped");
        assert_eq!(rows[2]["outcome"]["reason"], "ring_full");
        assert_eq!(rows[3]["outcome"]["status"], "skipped");
        assert_eq!(rows[3]["outcome"]["reason"], "effect_disabled");
    }

    #[test]
    fn actual_acked_vs_abandoned_full_report_and_fresh_epoch() {
        let (device, context, backend) = device(true).unwrap();
        let pipeline = G01::new(&device).unwrap();
        let mut recorder = unsafe {
            OwnedRecorder::new(
                &context,
                NonZeroU64::MIN,
                backend,
                &[G01_RESET_PIPELINE],
                1,
                2,
            )
        }
        .unwrap();
        let calls = Cell::new(0);
        let render = |ctx: &_| {
            calls.set(calls.get() + 1);
            pipeline.render(ctx)
        };
        let abandoned = recorder.begin(20).unwrap();
        let (work, status) = recorder
            .record(abandoned, G01_RESET_PIPELINE, render)
            .unwrap();
        work.unwrap();
        assert_eq!(status, RecordStatus::Queued);
        assert!(matches!(recorder.begin(21), Err(Error::ActiveFrame)));
        assert!(matches!(
            recorder.record(abandoned, G01_RESET_PIPELINE, render),
            Err(Error::DuplicatePass)
        ));
        recorder.abandon(abandoned).unwrap();
        assert!(matches!(
            recorder.submit_offscreen(abandoned),
            Err(Error::ForeignOrStaleTicket)
        ));

        let next = recorder.begin(21).unwrap();
        let (work, status) = recorder.record(next, G01_RESET_PIPELINE, render).unwrap();
        work.unwrap();
        assert_eq!(status, RecordStatus::Skipped(SkipReason::RingFull));
        assert_eq!(recorder.submit_offscreen(next).unwrap().ticket, next);
        let full = recorder.begin(22).unwrap();
        let (work, status) = recorder.record(full, G01_RESET_PIPELINE, render).unwrap();
        work.unwrap();
        assert_eq!(status, RecordStatus::ReportFull);
        recorder.submit_offscreen(full).unwrap();
        assert_eq!(calls.get(), 3);
        assert!(drain(&mut recorder).unwrap());
        let value = json(&report_json(&recorder.report().unwrap()).unwrap());
        let samples = rows(&value);
        assert_eq!(samples.len(), 2);
        // Actual query can resolve, but no real frame acknowledgement means
        // no numeric receipt even though later submitted work flushes it.
        assert_eq!(samples[0]["outcome"]["status"], "unavailable");
        assert_eq!(samples[0]["outcome"]["reason"], "submission_unavailable");
        assert_eq!(samples[1]["outcome"]["reason"], "ring_full");
        pipeline.verify_pixels(&device, &context);
        drop(recorder);

        let mut fresh = unsafe {
            OwnedRecorder::new(
                &context,
                NonZeroU64::new(2).unwrap(),
                backend,
                &[G01_RESET_PIPELINE],
                1,
                2,
            )
        }
        .unwrap();
        let current = fresh.begin(20).unwrap();
        assert!(matches!(
            fresh.record(abandoned, G01_RESET_PIPELINE, render),
            Err(Error::ForeignOrStaleTicket)
        ));
        assert_eq!(calls.get(), 3);
        let (work, status) = fresh.record(current, G01_RESET_PIPELINE, render).unwrap();
        work.unwrap();
        assert_eq!(status, RecordStatus::Queued);
        fresh.submit_offscreen(current).unwrap();
        assert!(drain(&mut fresh).unwrap());
        assert_eq!(
            rows(&json(&report_json(&fresh.report().unwrap()).unwrap())).len(),
            1
        );
    }

    #[test]
    fn actual_warp_callback_error_and_unwind_never_ack_numeric_success() {
        let (device, context, backend) = device(true).unwrap();
        let pipeline = G01::new(&device).unwrap();
        let mut recorder = unsafe {
            OwnedRecorder::new(
                &context,
                NonZeroU64::MIN,
                backend,
                &[G01_RESET_PIPELINE],
                2,
                4,
            )
        }
        .unwrap();
        let fail = recorder.begin(0).unwrap();
        let (work, status) = recorder
            .record(fail, G01_RESET_PIPELINE, |ctx| {
                pipeline.render(ctx).unwrap();
                Err::<(), _>("injected post-pass error")
            })
            .unwrap();
        assert_eq!(work, Err("injected post-pass error"));
        assert_eq!(status, RecordStatus::Queued);
        assert!(matches!(
            recorder.submit_offscreen(fail),
            Err(Error::FailedFrame)
        ));

        let unwind = recorder.begin(1).unwrap();
        assert!(
            catch_unwind(AssertUnwindSafe(|| {
                let _ = recorder.record(
                    unwind,
                    G01_RESET_PIPELINE,
                    |ctx| -> windows::core::Result<()> {
                        pipeline.render(ctx)?;
                        panic!("injected real-pass unwind");
                    },
                );
            }))
            .is_err()
        );
        assert!(matches!(
            recorder.submit_offscreen(unwind),
            Err(Error::FailedFrame)
        ));
        // Teardown explicitly submits otherwise-abandoned query commands for
        // observation only; neither failed frame receives a native frame ACK.
        unsafe { context.Flush() };
        assert!(drain(&mut recorder).unwrap());
        let value = json(&report_json(&recorder.report().unwrap()).unwrap());
        let samples = rows(&value);
        assert_eq!(samples.len(), 2);
        assert_eq!(samples[0]["outcome"]["reason"], "pass_failed");
        assert_eq!(samples[1]["outcome"]["reason"], "pass_unwound");
        for sample in samples {
            assert_eq!(sample["outcome"]["status"], "discarded");
            assert!(sample["outcome"].get("elapsed_ns").is_none());
        }
    }

    #[test]
    fn actual_warp_requires_all_configured_lanes_before_native_ack() {
        let (device, context, backend) = device(true).unwrap();
        let pipeline = G01::new(&device).unwrap();
        let unsupported = Pass {
            effect: EffectId::G02,
            ordinal: 0,
        };
        let mut recorder = unsafe {
            OwnedRecorder::new(
                &context,
                NonZeroU64::MIN,
                backend,
                &[G01_RESET_PIPELINE, unsupported],
                1,
                4,
            )
        }
        .unwrap();

        let incomplete = recorder.begin(0).unwrap();
        let (work, status) = recorder
            .record(incomplete, G01_RESET_PIPELINE, |ctx| pipeline.render(ctx))
            .unwrap();
        work.unwrap();
        assert_eq!(status, RecordStatus::Queued);
        assert!(matches!(
            recorder.submit_offscreen(incomplete),
            Err(Error::IncompleteFrame)
        ));
        assert!(matches!(
            recorder.submit_offscreen(incomplete),
            Err(Error::ForeignOrStaleTicket)
        ));

        let complete = recorder.begin(1).unwrap();
        let (work, status) = recorder
            .record(complete, G01_RESET_PIPELINE, |ctx| pipeline.render(ctx))
            .unwrap();
        work.unwrap();
        assert_eq!(status, RecordStatus::Skipped(SkipReason::RingFull));
        assert_eq!(
            recorder
                .skip(complete, unsupported, SkipReason::Unsupported)
                .unwrap(),
            RecordStatus::Skipped(SkipReason::Unsupported)
        );
        assert_eq!(
            recorder.submit_offscreen(complete).unwrap().ticket,
            complete
        );
        assert!(drain(&mut recorder).unwrap());
        let value = json(&report_json(&recorder.report().unwrap()).unwrap());
        let samples = rows(&value);
        assert_eq!(samples.len(), 3);
        assert_eq!(samples[0]["outcome"]["reason"], "submission_unavailable");
        assert_eq!(samples[1]["outcome"]["reason"], "ring_full");
        assert_eq!(samples[2]["effect"], "G02");
        assert_eq!(samples[2]["outcome"]["reason"], "unsupported");
        assert!(samples[0]["outcome"].get("elapsed_ns").is_none());
        assert!(samples[2]["outcome"].get("elapsed_ns").is_none());
        pipeline.verify_pixels(&device, &context);
    }
}
