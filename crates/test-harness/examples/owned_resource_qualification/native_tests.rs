use super::*;
#[test]
fn actual_warp_fixed_native_resource_and_view_qualification_receipt() {
    let report = collect(Driver::Warp).expect("actual owned WARP native device/arena");
    assert!(
        report.baseline_verified(),
        "required native WARP baseline must actually create and retire"
    );
    assert!(report.created_count() >= 4);
    let mut bytes = Vec::new();
    report.write_csv(&mut bytes).unwrap();
    let text = std::str::from_utf8(&bytes).unwrap();
    let mut lines = text.lines();
    let columns = lines.next().unwrap().split(',').collect::<Vec<_>>();
    let rows = lines
        .map(|line| line.split(',').collect::<Vec<_>>())
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), report::CASE_COUNT);
    let field = |i: usize, key: &str| rows[i][columns.iter().position(|&x| x == key).unwrap()];
    let mut actual_created = 0;
    let mut independently_qualified = field(0, "options_hresult") == "0";
    for (i, case) in Case::matrix().into_iter().enumerate() {
        assert_eq!(rows[i].len(), columns.len());
        assert_eq!(field(i, "case"), i.to_string());
        assert_eq!(field(i, "requested_driver"), "warp");
        assert_eq!(field(i, "observed_software"), "true");
        assert_eq!(field(i, "scope"), "owned_native_resource_creation_only");
        assert_eq!(field(i, "required_baseline_verified"), "true");
        assert_eq!(
            field(i, "required_baseline"),
            case.required_baseline().to_string()
        );
        assert_eq!(
            field(i, "expected_logical_bytes"),
            case.logical_bytes().to_string()
        );
        assert_eq!(field(i, "run_stop"), "complete");
        assert_eq!(field(i, "retired_owner_zero_refs"), "true");
        if field(i, "options_hresult") == "0" {
            for key in [
                "constant_buffer_offsetting",
                "constant_buffer_partial_update",
                "clear_view",
            ] {
                assert!(matches!(field(i, key), "true" | "false"));
            }
        } else {
            for key in [
                "constant_buffer_offsetting",
                "constant_buffer_partial_update",
                "clear_view",
            ] {
                assert_eq!(field(i, key), "");
            }
        }
        let mut reported = true;
        let mut required_bits = true;
        let mut count = 0;
        for (j, expected) in case.probes().into_iter().enumerate() {
            let form = format!("probe{j}_format");
            let req = format!("probe{j}_required_bits");
            let hr = format!("probe{j}_hresult");
            let flags = format!("probe{j}_flags");
            if let Some(expected) = expected {
                count += 1;
                assert_eq!(field(i, &form), expected);
                let required = field(i, &req).parse::<u32>().unwrap();
                let exact_required = match case {
                    Case::Texture(_, role) => {
                        (D3D11_FORMAT_SUPPORT_TEXTURE2D.0
                            | D3D11_FORMAT_SUPPORT_SHADER_LOAD.0
                            | if role == Role::Color || role == Role::ColorStorage {
                                D3D11_FORMAT_SUPPORT_RENDER_TARGET.0
                            } else {
                                0
                            }
                            | if role == Role::Storage || role == Role::ColorStorage {
                                D3D11_FORMAT_SUPPORT_TYPED_UNORDERED_ACCESS_VIEW.0
                            } else {
                                0
                            }) as u32
                    }
                    Case::Depth(_) => [
                        D3D11_FORMAT_SUPPORT_TEXTURE2D.0 as u32,
                        D3D11_FORMAT_SUPPORT_DEPTH_STENCIL.0 as u32,
                        D3D11_FORMAT_SUPPORT_SHADER_LOAD.0 as u32,
                    ][j],
                    _ => panic!("buffer format probe not applicable"),
                };
                assert_eq!(required, exact_required);
                let raw = field(i, &hr).parse::<i32>().unwrap();
                if raw == 0 {
                    let f = field(i, &flags).parse::<u32>().unwrap();
                    required_bits &= f & required == required;
                } else {
                    reported = false;
                    assert_eq!(field(i, &flags), "");
                }
            } else {
                for key in [&form, &req, &hr, &flags] {
                    assert_eq!(field(i, key), "");
                }
            }
        }
        let advertised = if count == 0 {
            "not_applicable"
        } else if !reported {
            "unreported"
        } else if required_bits {
            "all_required_bits"
        } else {
            "missing_required_bits"
        };
        assert_eq!(field(i, "advertised"), advertised);
        let status = field(i, "arena_result");
        if case.required_baseline() {
            assert_eq!(status, "created_verified");
            assert!(matches!(advertised, "all_required_bits" | "not_applicable"));
        }
        independently_qualified &= match status {
            "created_verified" => matches!(advertised, "all_required_bits" | "not_applicable"),
            "arena_unsupported_format" => advertised == "missing_required_bits",
            _ => false,
        };
        match status {
            "created_verified" => {
                actual_created += 1;
                assert_eq!(
                    field(i, "actual_logical_bytes"),
                    case.logical_bytes().to_string()
                );
                assert_eq!(
                    field(i, "actual_owned_native_refs"),
                    case.native_refs().to_string()
                );
                assert_eq!(field(i, "arena_hresult"), "");
                assert_ne!(advertised, "unreported");
            }
            "arena_unsupported_format" => {
                assert_eq!(field(i, "arena_hresult"), "");
                assert_eq!(field(i, "actual_logical_bytes"), "");
                assert_eq!(field(i, "actual_owned_native_refs"), "");
            }
            "arena_native_failure" => {
                assert!(field(i, "arena_hresult").parse::<i32>().unwrap() < 0);
                assert_eq!(field(i, "actual_logical_bytes"), "");
                assert_eq!(field(i, "actual_owned_native_refs"), "");
            }
            "not_attempted_unreported_probe" => {
                assert_eq!(advertised, "unreported");
                assert_eq!(field(i, "arena_hresult"), "");
                assert_eq!(field(i, "actual_logical_bytes"), "");
                assert_eq!(field(i, "actual_owned_native_refs"), "");
            }
            other => panic!("actual native qualification stopped/invariant failed: {other}"),
        }
    }
    assert_eq!(actual_created, report.created_count());
    assert_eq!(independently_qualified, report.successful());
    for i in 0..rows.len() {
        assert_eq!(
            field(i, "qualification_complete"),
            independently_qualified.to_string()
        );
        assert_eq!(field(i, "created_cases"), actual_created.to_string());
    }
    // Optional unsupported/unreported/failure cases are not silently skipped or
    // forced to 'supported'. The exact CLI qualification result stays in CSV.
    let mut stdout = io::stdout().lock();
    stdout.write_all(&bytes).unwrap();
    stdout.flush().unwrap();
}
