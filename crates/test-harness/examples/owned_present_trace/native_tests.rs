use super::*;
fn data(bytes: &[u8]) -> (Vec<&str>, Vec<Vec<&str>>) {
    let text = std::str::from_utf8(bytes).unwrap();
    let mut lines = text.lines();
    let columns = lines.next().unwrap().split(',').collect::<Vec<_>>();
    let rows = lines
        .map(|line| line.split(',').collect::<Vec<_>>())
        .collect::<Vec<_>>();
    assert!(rows.iter().all(|row| row.len() == columns.len()));
    (columns, rows)
}
#[test]
fn actual_hidden_warp_present_hresult_clock_and_resize_boundaries() {
    let run = collect(Driver::Warp).expect("actual owned WARP native setup");
    assert!(
        run.success(),
        "native trace did not complete: {:?}",
        run.trace.stop()
    );
    assert_eq!(run.pixel_witnesses, PLANNED);
    assert!(run.meta.software);
    let mut bytes = Vec::new();
    run.csv(&mut bytes).unwrap();
    let (columns, rows) = data(&bytes);
    assert_eq!(rows.len(), 15);
    let field =
        |row: usize, name: &str| rows[row][columns.iter().position(|&x| x == name).unwrap()];
    let mut previous: Option<(u64, u128)> = None;
    let mut last_end = None;
    let mut attempts = 0;
    let mut resize = 0;
    let mut suspends = 0;
    for i in 0..rows.len() {
        assert_eq!(field(i, "event_sequence").parse::<usize>().unwrap(), i + 1);
        assert_eq!(field(i, "run_stop"), "complete");
        assert_eq!(field(i, "attempted_present_calls"), "12");
        assert_eq!(field(i, "pixel_witnesses"), "12");
        assert_eq!(field(i, "requested_driver"), "warp");
        assert_eq!(field(i, "observed_software"), "true");
        let before = field(i, "surface_generation_before")
            .parse::<u64>()
            .unwrap();
        let after = field(i, "surface_generation_after").parse::<u64>().unwrap();
        match field(i, "event_kind") {
            "present" => {
                attempts += 1;
                assert_eq!(
                    field(i, "present_attempt").parse::<u32>().unwrap(),
                    attempts
                );
                assert_eq!(before, after);
                assert_eq!(field(i, "clock_valid"), "true");
                let a = field(i, "present_start_ns").parse::<u128>().unwrap();
                let b = field(i, "present_end_ns").parse::<u128>().unwrap();
                assert!(b >= a);
                if let Some(last) = last_end {
                    assert!(a >= last);
                }
                last_end = Some(b);
                assert_eq!(
                    field(i, "cpu_present_call_ns").parse::<u128>().unwrap(),
                    b - a
                );
                let hr = field(i, "dxgi_hresult").parse::<i32>().unwrap();
                // Hidden WARP may actually be occluded. Never manufacture an
                // accepted status, require visible display, or require a delta.
                match hr {
                    0 => {
                        assert_eq!(field(i, "present_outcome"), "accepted_s_ok");
                        let expected = previous
                            .filter(|(generation, _)| *generation == before)
                            .map(|(_, start)| a - start)
                            .map(|v| v.to_string())
                            .unwrap_or_default();
                        assert_eq!(
                            field(i, "adjacent_accepted_call_start_interval_ns"),
                            expected
                        );
                        previous = Some((before, a));
                    }
                    OCCLUDED => {
                        assert_eq!(field(i, "present_outcome"), "occluded");
                        assert_eq!(field(i, "adjacent_accepted_call_start_interval_ns"), "");
                        previous = None;
                    }
                    other => panic!("unexpected actual Present HRESULT {other:#x}"),
                }
            }
            "resize_completed" => {
                resize += 1;
                assert_eq!(after, before + 1);
                assert_eq!(field(i, "dxgi_hresult"), "0");
                let expected = if resize == 1 { FIRST } else { SECOND };
                assert_eq!(field(i, "chain_width").parse::<u32>().unwrap(), expected[0]);
                assert_eq!(
                    field(i, "chain_height").parse::<u32>().unwrap(),
                    expected[1]
                );
                assert_eq!(field(i, "present_start_ns"), "");
                previous = None;
            }
            "suspend_zero" => {
                suspends += 1;
                assert_eq!(after, before);
                assert_eq!(field(i, "observed_client_width"), "0");
                assert_eq!(field(i, "observed_client_height"), "0");
                assert_eq!(field(i, "dxgi_hresult"), "");
                assert_eq!(field(i, "present_start_ns"), "");
                previous = None;
            }
            other => panic!("unexpected native event {other}"),
        }
    }
    assert_eq!((attempts, resize, suspends), (12, 2, 1));
    let mut stdout = io::stdout().lock();
    stdout.write_all(&bytes).unwrap();
    stdout.flush().unwrap();
}
#[test]
fn actual_held_backbuffer_resize_hresult_refuses_generation_and_future_present() {
    let owned = Owned::new(Driver::Warp, 1).unwrap();
    let mut trace = Trace::new(FIRST).unwrap();
    let mut witnesses = 0;
    owned
        .present(&mut trace, &mut witnesses, Instant::now(), FIRST)
        .unwrap();
    assert!(trace.stop().is_none());
    assert_eq!(witnesses, 1);
    // Actual retained native backbuffer reference; ResizeBuffers must refuse.
    let held: ID3D11Texture2D = unsafe { owned.chain.GetBuffer(0) }.unwrap();
    owned.resize(&mut trace, SECOND).unwrap();
    assert_eq!(trace.stop(), Some(Stop::ResizeFailure));
    assert_eq!(owned.extent().unwrap(), FIRST);
    owned.verify_state().unwrap();
    assert!(trace.reserve_present(FIRST).is_err());
    assert!(owned.resize(&mut trace, FIRST).is_err());
    // Stopped admission refuses before a client/native resize or new Present.
    let mut rect = RECT::default();
    unsafe {
        GetClientRect(owned.window.0, &mut rect).unwrap();
    }
    assert_eq!(
        [rect.right, rect.bottom],
        [SECOND[0] as i32, SECOND[1] as i32]
    );
    assert_eq!(owned.extent().unwrap(), FIRST);
    let mut bytes = Vec::new();
    trace.write_csv(&mut bytes, owned.meta, witnesses).unwrap();
    let (columns, rows) = data(&bytes);
    assert_eq!(rows.len(), 2);
    let field = |name: &str| rows[1][columns.iter().position(|&x| x == name).unwrap()];
    assert_eq!(field("event_kind"), "resize_refused");
    assert_eq!(field("dxgi_hresult"), DXGI_ERROR_INVALID_CALL.0.to_string());
    assert_eq!(field("surface_generation_before"), "1");
    assert_eq!(field("surface_generation_after"), "1");
    assert_eq!(field("resize_observed_width"), FIRST[0].to_string());
    assert_eq!(field("resize_observed_height"), FIRST[1].to_string());
    assert_eq!(field("present_start_ns"), "");
    drop(held);
    let mut stdout = io::stdout().lock();
    stdout.write_all(&bytes).unwrap();
    stdout.flush().unwrap();
}
