//! Schema 2 metadata. Only enumerated first-party fixture contracts are supported.
//! The on-disk contract must equal the selected layout, including types and empty lists.
use crate::Layout;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Effect {
    effect_id: String,
    effect_version: String,
    scope: String,
    author: String,
    license: String,
    inputs: Vec<Port>,
    outputs: Vec<Port>,
    requirements: Requirements,
    dependencies: Vec<String>,
    tunable_params: Vec<Tunable>,
    quality: Quality,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    color_transform: Option<ColorTransform>,
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Port {
    name: String,
    format: String,
    binding: Binding,
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Binding {
    SystemValue {
        stage: String,
        semantic: String,
    },
    ShaderResource {
        stage: String,
        slot: u8,
    },
    ProgramUav {
        program: String,
        slot: u8,
    },
    ProgramResource {
        stage: String,
        slot: u8,
        program: String,
    },
    ProgramConstantField {
        stage: String,
        slot: u8,
        program: String,
        offset_bytes: u16,
    },
    VertexAttribute {
        slot: u8,
        semantic: String,
        index: u8,
        offset_bytes: u16,
    },
    ConstantField {
        stage: String,
        slot: u8,
        offset_bytes: u16,
        active: bool,
    },
    RenderTarget {
        slot: u8,
    },
    DepthStencil {},
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Requirements {
    api: String,
    min_feature_level: String,
    shader_model: String,
    capabilities: Vec<String>,
    topology: String,
    samples: u8,
    viewport: String,
    culling: String,
    blending: String,
    depth: String,
    vertex_stride_bytes: u16,
    vs_b0_bytes: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ps_b1_bytes: Option<u16>,
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Tunable {
    name: String,
    default: f64,
    min: f64,
    max: f64,
    unit: String,
}
#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Quality {
    applicability: String,
    levels: Vec<String>,
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct ColorTransform {
    input_domain: String,
    output_domain: String,
    knee: f64,
    white_point: f64,
    shoulder_power: u8,
    transfer: String,
    alpha: String,
}

fn port(name: &str, format: &str, binding: Binding) -> Port {
    Port {
        name: name.into(),
        format: format.into(),
        binding,
    }
}
fn attr(name: &str, semantic: &str, format: &str, offset_bytes: u16) -> Port {
    port(
        name,
        format,
        Binding::VertexAttribute {
            slot: 0,
            semantic: semantic.into(),
            index: 0,
            offset_bytes,
        },
    )
}
fn cb(name: &str, format: &str, offset_bytes: u16, active: bool) -> Port {
    port(
        name,
        format,
        Binding::ConstantField {
            stage: "vertex".into(),
            slot: 0,
            offset_bytes,
            active,
        },
    )
}

pub(super) fn expected(layout: Layout) -> Effect {
    let base_rt = || port("color", "R8G8B8A8_UNORM", Binding::RenderTarget { slot: 0 });
    let (id, inputs, outputs, caps, viewport, depth, stride, b0) = match layout {
        Layout::Copy => (
            "gge.reference.copy",
            vec![
                port(
                    "vertex_id",
                    "UINT32",
                    Binding::SystemValue {
                        stage: "vertex".into(),
                        semantic: "SV_VertexID".into(),
                    },
                ),
                port(
                    "source_color",
                    "R8G8B8A8_UNORM",
                    Binding::ShaderResource {
                        stage: "pixel".into(),
                        slot: 0,
                    },
                ),
            ],
            vec![base_rt()],
            vec!["owned_color_ldr"],
            "origin_zero_source_extent",
            "off",
            0,
            0,
        ),
        Layout::CloudReference | Layout::CloudWeatherReference => {
            let weather = matches!(layout, Layout::CloudWeatherReference);
            let program = if weather {
                "cloud_weather_cs"
            } else {
                "cloud_volume_cs"
            };
            let resource = |name, slot| {
                port(
                    name,
                    "R32G32B32A32_FLOAT",
                    Binding::ShaderResource {
                        stage: "compute".into(),
                        slot,
                    },
                )
            };
            let mut inputs = vec![
                resource("owned_scene_linear_rec709", 0),
                resource("unit_world_ray_and_opaque_distance_m", 1),
            ];
            for (field, format, offset_bytes) in [
                ("origin_time", "FLOAT4", 0),
                ("box_min_extinction_per_meter", "FLOAT4", 16),
                ("box_max_variation", "FLOAT4", 32),
                ("wind_scale", "FLOAT4", 48),
                ("sun_direction_g", "FLOAT4", 64),
                ("sun_radiance", "FLOAT4", 80),
                ("ambient", "FLOAT4", 96),
                ("extent_steps_seed", "UINT4", 112),
            ] {
                inputs.push(port(
                    field,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        slot: 0,
                        program: program.into(),
                        offset_bytes,
                    },
                ));
            }
            if weather {
                inputs.push(port(
                    "coverage_extinction_gain_feather_vertical_taper",
                    "FLOAT4",
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        slot: 0,
                        program: program.into(),
                        offset_bytes: 128,
                    },
                ));
            }
            let outputs = [
                ("cloud_composite_linear_rec709", 0),
                ("premultiplied_scatter_and_transmittance", 1),
            ]
            .into_iter()
            .map(|(name, slot)| {
                port(
                    name,
                    "R32G32B32A32_FLOAT",
                    Binding::ProgramUav {
                        program: program.into(),
                        slot,
                    },
                )
            })
            .collect();
            let mut caps = vec![
                "owned_synthetic_same_frame_ray_and_linear_color",
                "finite_metres_and_opaque_distance_not_device_depth",
                "strictly_distinct_single_mip_equal_extent",
                "8x8_compute_group_4096_extent_per_axis",
                "at_most_64_midpoint_samples",
                "stateless_scripted_clock_and_world_seed",
                "no_temporal_feedback_or_game_inputs",
            ];
            if weather {
                caps.extend([
                    "compute_b0_144_bytes",
                    "bounded_weather_coverage_density_and_shape",
                    "same_world_wind_and_seed_through_profile_blend",
                ]);
            }
            (
                if weather {
                    "gge.reference.cloud-weather-volume"
                } else {
                    "gge.reference.cloud-volume"
                },
                inputs,
                outputs,
                caps,
                "compute_no_viewport",
                "opaque_ray_distance_clip",
                0,
                0,
            )
        }
        Layout::AutoExposure => {
            let resource = |name, fmt, stage: &str, program: &str, slot| {
                port(
                    name,
                    fmt,
                    Binding::ProgramResource {
                        stage: stage.into(),
                        slot,
                        program: program.into(),
                    },
                )
            };
            let mut rows = vec![
                resource(
                    "pre_ui_scene_linear_rec709",
                    "R32G32B32A32_FLOAT",
                    "compute",
                    "exposure_histogram_cs",
                    0,
                ),
                resource(
                    "prior_exposure_state",
                    "R32G32B32A32_FLOAT",
                    "compute",
                    "exposure_adapt_cs",
                    1,
                ),
                resource(
                    "pre_ui_scene_linear_rec709",
                    "R32G32B32A32_FLOAT",
                    "pixel",
                    "exposure_preview_ps",
                    0,
                ),
                resource(
                    "new_exposure_state",
                    "R32G32B32A32_FLOAT",
                    "pixel",
                    "exposure_preview_ps",
                    1,
                ),
            ];
            for name in ["exposure_reset_cs", "exposure_adapt_cs"] {
                rows.push(resource(
                    "bounded_luminance_histogram",
                    "R32_UINT[256]",
                    "compute",
                    name,
                    0,
                ));
                for (field, offset) in [("range", 0), ("timing", 16)] {
                    rows.push(port(
                        field,
                        "FLOAT4",
                        Binding::ProgramConstantField {
                            stage: "compute".into(),
                            slot: 0,
                            program: name.into(),
                            offset_bytes: offset,
                        },
                    ));
                }
            }
            let uav = |name, fmt, program: &str| {
                port(
                    name,
                    fmt,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot: 0,
                    },
                )
            };
            (
                "gge.reference.auto-exposure",
                rows,
                vec![
                    uav(
                        "bounded_luminance_histogram",
                        "R32_UINT[256]",
                        "exposure_histogram_cs",
                    ),
                    uav(
                        "reset_state",
                        "R32G32B32A32_FLOAT[1x1]",
                        "exposure_reset_cs",
                    ),
                    uav(
                        "adapted_state",
                        "R32G32B32A32_FLOAT[1x1]",
                        "exposure_adapt_cs",
                    ),
                    port(
                        "sdr_srgb_encoded",
                        "R8G8B8A8_UNORM",
                        Binding::RenderTarget { slot: 0 },
                    ),
                ],
                vec![
                    "owned_pre_ui_scene_linear_rec709",
                    "valid_frame_and_monotonic_submission_clock",
                    "bounded_4096_extent_per_axis",
                    "256_log2_bins_-12_12",
                    "trim_5_percent_per_tail",
                    "previous_state_only_on_adapt",
                    "separate_uav_srv_no_readback",
                    "distinct_equal_extent_preview",
                ],
                "origin_zero_source_extent",
                "off",
                0,
                0,
            )
        }
        Layout::PreviewSdr => (
            "gge.reference.preview-sdr",
            vec![port(
                "pre_ui_scene_linear_rec709",
                "R32G32B32A32_FLOAT",
                Binding::ShaderResource {
                    stage: "pixel".into(),
                    slot: 0,
                },
            )],
            vec![port(
                "sdr_srgb_encoded",
                "R8G8B8A8_UNORM",
                Binding::RenderTarget { slot: 0 },
            )],
            vec![
                "owned_pre_ui_scene_linear_rec709",
                "matched_frame_resource_generation",
                "explicit_linear_views_no_hardware_transfer",
                "distinct_equal_extent_targets",
            ],
            "origin_zero_source_extent",
            "off",
            0,
            0,
        ),
        Layout::SceneDepth => (
            "gge.reference.scene-depth",
            vec![
                attr("world_position", "POSITION", "R32G32B32_FLOAT", 0),
                attr("world_normal", "NORMAL", "R32G32B32_FLOAT", 12),
                attr("vertex_color", "COLOR", "R32G32B32A32_FLOAT", 24),
                cb("current_vp", "ROW_MAJOR_FLOAT4X4", 0, true),
                cb("previous_vp", "ROW_MAJOR_FLOAT4X4", 64, false),
                cb("controls", "FLOAT4", 128, false),
            ],
            vec![
                base_rt(),
                port("depth", "D32_FLOAT", Binding::DepthStencil {}),
            ],
            vec![
                "owned_geometry",
                "validated_current_camera",
                "writable_depth_target",
            ],
            "origin_zero_target_extent",
            "less_write_clip_zero_to_one",
            40,
            144,
        ),
        Layout::SurfaceMotion | Layout::LitWater => {
            let lit = matches!(layout, Layout::LitWater);
            let ps = if lit {
                "lit_history_ps"
            } else {
                "surface_history_ps"
            };
            let mut inputs = vec![
                attr("world_position", "POSITION", "R32G32B32_FLOAT", 0),
                attr("world_normal", "NORMAL", "R32G32B32_FLOAT", 12),
                cb("current_vp", "ROW_MAJOR_FLOAT4X4", 0, true),
                cb("previous_vp", "ROW_MAJOR_FLOAT4X4", 64, true),
                cb("controls", "FLOAT4", 128, true),
                port(
                    "history_controls",
                    "FLOAT4",
                    Binding::ProgramConstantField {
                        stage: "pixel".into(),
                        slot: 0,
                        program: ps.into(),
                        offset_bytes: 128,
                    },
                ),
                port(
                    "previous_depth",
                    "R32_FLOAT",
                    Binding::ProgramResource {
                        stage: "pixel".into(),
                        slot: 0,
                        program: ps.into(),
                    },
                ),
            ];
            let mut outputs = vec![
                port(
                    "world_normal_xyz_valid",
                    "R32G32B32A32_FLOAT",
                    Binding::RenderTarget { slot: 0 },
                ),
                port(
                    "previous_minus_current_uv_valid_reason",
                    "R32G32B32A32_FLOAT",
                    Binding::RenderTarget { slot: 1 },
                ),
            ];
            let mut caps = vec![
                "owned_static_geometry",
                "validated_current_camera",
                "writable_depth_target",
                if lit {
                    "three_float_and_one_uint_mrts"
                } else {
                    "two_float_mrts"
                },
                "previous_depth_and_camera_only_for_history_program",
            ];
            if lit {
                for (field, offset) in [
                    ("world_surface_to_light_intensity", 0),
                    ("linear_albedo_water_flag", 16),
                    ("ambient_diffuse_reserved_zero", 32),
                ] {
                    inputs.push(port(
                        field,
                        "FLOAT4",
                        Binding::ConstantField {
                            stage: "pixel".into(),
                            slot: 1,
                            offset_bytes: offset,
                            active: true,
                        },
                    ));
                }
                outputs.extend([
                    port(
                        "scene_linear_radiance",
                        "R32G32B32A32_FLOAT",
                        Binding::RenderTarget { slot: 2 },
                    ),
                    port(
                        "visible_water_material",
                        "R32_UINT",
                        Binding::RenderTarget { slot: 3 },
                    ),
                ]);
                caps.extend([
                    "validated_directional_light",
                    "explicit_per_draw_material",
                    "opaque_water_mesh_for_coverage_only",
                ]);
            }
            outputs.push(port("current_depth", "D32_FLOAT", Binding::DepthStencil {}));
            (
                if lit {
                    "gge.reference.lit-water"
                } else {
                    "gge.reference.surface-motion"
                },
                inputs,
                outputs,
                caps,
                "origin_zero_target_extent",
                "less_write_clip_zero_to_one",
                40,
                144,
            )
        }
    };
    Effect {
        effect_id: id.into(),
        effect_version: "1.0.0".into(),
        scope: "owned_synthetic_fixture".into(),
        author: "GGE contributors".into(),
        license: "MIT".into(),
        inputs,
        outputs,
        requirements: Requirements {
            api: "D3D11".into(),
            min_feature_level: "11_0".into(),
            shader_model: "5_0".into(),
            capabilities: caps.into_iter().map(str::to_owned).collect(),
            topology: if matches!(
                layout,
                Layout::CloudReference | Layout::CloudWeatherReference
            ) {
                "compute_only"
            } else if matches!(layout, Layout::AutoExposure) {
                "compute_then_triangle_list"
            } else {
                "triangle_list"
            }
            .into(),
            samples: 1,
            viewport: viewport.into(),
            culling: "none".into(),
            blending: "off".into(),
            depth: depth.into(),
            vertex_stride_bytes: stride,
            vs_b0_bytes: b0,
            ps_b1_bytes: matches!(layout, Layout::LitWater).then_some(48),
        },
        dependencies: match layout {
            Layout::LitWater => vec!["gge.d3d11.surface-motion.v1:surface_vs".into()],
            Layout::PreviewSdr | Layout::AutoExposure => {
                vec!["gge.d3d11.copy.v1:fullscreen_vs".into()]
            }
            _ => vec![],
        },
        color_transform: matches!(layout, Layout::PreviewSdr | Layout::AutoExposure).then(|| {
            ColorTransform {
                input_domain: "scene_linear_rec709_nonnegative".into(),
                output_domain: "sdr_srgb_encoded_in_unorm".into(),
                knee: 0.25,
                white_point: 4.0,
                shoulder_power: 5,
                transfer: "iec_srgb_once".into(),
                alpha: "straight_linear_passthrough_quantized_unorm8".into(),
            }
        }),
        tunable_params: if matches!(layout, Layout::AutoExposure) {
            [
                ("middle_gray", 0.18, 0.01, 1.0, "linear_relative"),
                ("min_ev", -6., -12., 0., "stops"),
                ("max_ev", 6., 0., 12., "stops"),
                ("brighten_half_life", 1., 0.01, 16., "seconds"),
                ("darken_half_life", 0.25, 0.01, 16., "seconds"),
            ]
            .into_iter()
            .map(|(name, default, min, max, unit)| Tunable {
                name: name.into(),
                default,
                min,
                max,
                unit: unit.into(),
            })
            .collect()
        } else {
            vec![]
        },
        quality: Quality {
            applicability: "not_applicable_reference_fixture".into(),
            levels: vec![],
        },
    }
}
