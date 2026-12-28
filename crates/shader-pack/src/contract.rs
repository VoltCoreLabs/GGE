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
    /// Exact entry-local RTV role for the new multi-program split G01 pack.
    ProgramRenderTarget {
        program: String,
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
    if matches!(layout, Layout::AoRuntimeLab) {
        let mut effect = expected(Layout::AoOwnedLab);
        effect.effect_id = "gge.reference.ao-runtime-lab".into();
        effect.inputs.extend([
            port(
                "owned_geometry_extent_variant",
                "UINT4",
                Binding::ProgramConstantField {
                    stage: "pixel".into(),
                    program: "owned_geometry_ps".into(),
                    slot: 0,
                    offset_bytes: 0,
                },
            ),
            port(
                "vertex_id",
                "UINT32",
                Binding::SystemValue {
                    stage: "vertex".into(),
                    semantic: "SV_VertexID".into(),
                },
            ),
        ]);
        effect.outputs.extend([
            port(
                "analytic_world_normal_valid",
                "R32G32B32A32_FLOAT",
                Binding::RenderTarget { slot: 0 },
            ),
            port(
                "analytic_motion_status",
                "R32G32B32A32_FLOAT",
                Binding::RenderTarget { slot: 1 },
            ),
            port("analytic_depth", "D32_FLOAT", Binding::DepthStencil {}),
        ]);
        effect.requirements.topology = "triangle_list_then_compute".into();
        effect.requirements.viewport = "origin_zero_target_extent".into();
        effect.requirements.depth = "owned_fullscreen_depth_write".into();
        effect
            .requirements
            .capabilities
            .push("analytic_geometry_ps_b0_16_bytes_mrt_and_depth".into());
        effect
            .dependencies
            .push("gge.d3d11.copy.v1:fullscreen_vs".into());
        return effect;
    }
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
        Layout::LdrGainOwnedLab => (
            "gge.reference.ldr-gain-owned-lab",
            vec![
                port(
                    "final_display_srgb_encoded",
                    "R8G8B8A8_UNORM",
                    Binding::ShaderResource {
                        stage: "pixel".into(),
                        slot: 0,
                    },
                ),
                port(
                    "linear_gain_reserved",
                    "FLOAT4",
                    Binding::ProgramConstantField {
                        stage: "pixel".into(),
                        slot: 0,
                        program: "owned_ldr_gain_ps".into(),
                        offset_bytes: 0,
                    },
                ),
            ],
            vec![port(
                "final_display_srgb_encoded_original_alpha",
                "R8G8B8A8_UNORM",
                Binding::RenderTarget { slot: 0 },
            )],
            vec![
                "explicit_current_owned_final_ldr_no_hud_or_game_inference",
                "point_load_srgb_decode_linear_gain_clamp_encode_once_unorm_views",
                "immutable_ps_b0_16_bytes_gain_reserved_zero",
                "identity_one_original_no_optional_work",
                "original_alpha_and_distinct_equal_extent_output",
            ],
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
        Layout::AoReducedOwnedLab => {
            let gather = "ao_reduced_gather_cs";
            let upsample = "ao_edge_upsample_cs";
            let f = "R32G32B32A32_FLOAT";
            let resource = |program: &str, name, format, slot| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            let field = |program: &str, name, format, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        program: program.into(),
                        slot: 0,
                        offset_bytes,
                    },
                )
            };
            let output = |program: &str, name, slot| {
                port(
                    name,
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot,
                    },
                )
            };
            let mut inputs = Vec::new();
            for program in [gather, upsample] {
                inputs.extend([
                    resource(program, "current_forward_device_depth", "R32_FLOAT", 0),
                    resource(program, "current_world_normal_valid", f, 1),
                    resource(program, "actual_current_level1_metric_range", f, 2),
                    field(program, "qualified_projection", "FLOAT4", 0),
                    field(program, "radius_bias_strength_zero", "FLOAT4", 16),
                    field(program, "full_extent_kernel", "UINT4", 32),
                ]);
            }
            inputs.push(resource(
                upsample,
                "actual_reduced_representative_sample",
                f,
                3,
            ));
            (
                "gge.reference.owned-ao-reduced",
                inputs,
                vec![
                    output(gather, "half_visibility_support_representative_xy", 0),
                    output(upsample, "full_fresh_ao", 0),
                    output(upsample, "full_metric_view_position", 1),
                ],
                vec![
                    "owned_same_frame_forward_d32_normal_actual_shared_depth_level1",
                    "coherent_fully_valid_odd_footprint_representative",
                    "t0_t2_u0_b0_48_bytes_gather_8x8_compute",
                    "t0_t3_u0_u1_b0_48_bytes_upsample_8x8_compute",
                    "compatible_metric_depth_normal_weighted_neutral_fallback",
                    "cold_only_ambient_composite_no_game_inputs",
                ],
                "compute_no_viewport",
                "forward_metric_depth_range",
                0,
                0,
            )
        }
        Layout::DepthHierarchyOwnedLab => {
            let seed = "depth_hierarchy_seed_cs";
            let reduce = "depth_hierarchy_reduce_cs";
            let f = "R32G32B32A32_FLOAT";
            let resource = |program: &str, name, format| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot: 0,
                    },
                )
            };
            let field = |program: &str, name, format, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        program: program.into(),
                        slot: 0,
                        offset_bytes,
                    },
                )
            };
            let output = |program: &str, name| {
                port(
                    name,
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot: 0,
                    },
                )
            };
            (
                "gge.reference.owned-depth-hierarchy",
                vec![
                    resource(seed, "current_forward_device_depth", "R32_FLOAT"),
                    field(seed, "metric_projection_near_far_zeros", "FLOAT4", 0),
                    field(seed, "original_extent_level1_zero", "UINT4", 16),
                    resource(reduce, "exact_previous_metric_range", f),
                    field(reduce, "reserved_zero", "FLOAT4", 0),
                    field(reduce, "original_extent_current_level_zero", "UINT4", 16),
                ],
                vec![
                    output(seed, "half_first_metric_range"),
                    output(reduce, "next_metric_range"),
                ],
                vec![
                    "owned_current_forward_d32_metric_projection",
                    "t0_u0_b0_32_bytes_8x8_compute",
                    "distinct_single_mip_ceil_half_levels",
                    "metric_min_max_valid_count_footprint_count",
                    "invalid_is_not_sky_or_inferred_depth",
                    "bounded_4096_axis_12_levels_no_history",
                ],
                "compute_no_viewport",
                "forward_metric_depth_range",
                0,
                0,
            )
        }
        Layout::CloudShadowLab => {
            let program = "cloud_shadow_cs";
            let f = "R32G32B32A32_FLOAT";
            let d = "R32_FLOAT";
            let resource = |name, format, slot| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            let field = |name, format, slot, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        slot,
                        program: program.into(),
                        offset_bytes,
                    },
                )
            };
            let uav = |name, slot| {
                port(
                    name,
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot,
                    },
                )
            };
            (
                "gge.reference.owned-cloud-shadow-lab",
                vec![
                    resource("owned_original_linear", f, 2),
                    resource("known_owned_sun_direct_component", f, 3),
                    resource("native_metric_d32_depth", d, 4),
                    resource("native_world_normal", f, 5),
                    resource("explicit_ground_receiver_mask", f, 6),
                    field("cloud_origin_time", "FLOAT4", 0, 0),
                    field("cloud_box_min_extinction", "FLOAT4", 0, 16),
                    field("cloud_box_max_variation", "FLOAT4", 0, 32),
                    field("cloud_wind_scale", "FLOAT4", 0, 48),
                    field("cloud_unit_sun_phase", "FLOAT4", 0, 64),
                    field("cloud_sun_radiance_reserved", "FLOAT4", 0, 80),
                    field("cloud_ambient_reserved", "FLOAT4", 0, 96),
                    field("cloud_extent_steps_seed", "UINT4", 0, 112),
                    field("cloud_weather_shape", "FLOAT4", 0, 128),
                    field("receiver_metric_projection", "FLOAT4", 1, 0),
                    field("shadow_strength_reserved", "FLOAT4", 1, 16),
                ],
                vec![
                    uav("cloud_attenuated_direct_original_alpha", 2),
                    uav("actual_metric_entry_exit_transmittance_steps", 3),
                    uav("receiver_ray_hit_changed_reserved", 4),
                ],
                vec![
                    "exact_existing_cloud_weather_world_density_source_include",
                    "exact_cloud_geometry_camera_clock_stamp_quality",
                    "known_native_ground_depth_normal_receiver_and_direct_component",
                    "bounded_upward_sun_ray_through_actual_volume",
                    "16_32_64_midpoint_steps_no_temporal_image_feedback",
                    "compute_b0_existing_cloud_144_bytes_and_b1_receiver_32_bytes",
                    "included_march_t0_t1_u0_u1_unreachable_not_bound",
                    "8x8_compute_groups_at_most_262144_lab_pixels",
                    "empty_below_horizon_off_zero_strength_original_no_optional_work",
                    "preserve_unclassified_ambient_alpha_raw_inactive",
                    "no_game_lighting_stage_sky_inference_or_physical_timing_claim",
                ],
                "compute_no_viewport",
                "actual_native_forward_d32_geometry_only",
                0,
                0,
            )
        }
        Layout::ColorLutOwnedLab => {
            let program = "owned_color_lut_cs";
            let f = "R32G32B32A32_FLOAT";
            let resource = |name, slot| {
                port(
                    name,
                    f,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            (
                "gge.reference.owned-display-linear-color-lut",
                vec![
                    resource("owned_post_tone_map_display_linear_rec709", 0),
                    resource("immutable_unit_3d_lut_atlas_r_fastest_g_b", 1),
                ],
                vec![port(
                    "lut_display_linear_rec709_original_alpha",
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot: 0,
                    },
                )],
                vec![
                    "explicit_post_tone_map_display_linear_rec709_before_transfer",
                    "explicit_owner_known_unit_display_linear_lut_space",
                    "immutable_srv_only_f4_atlas_width_n_squared_height_n_2_to_33",
                    "bounded_eight_texel_trilinear_r_then_g_then_b",
                    "off_or_exact_grid_identity_original_no_optional_work",
                    "raw_original_alpha_and_unqualified_pixel_fallback",
                    "no_exposure_tone_mapping_transfer_hud_or_game_authority",
                    "no_constants_or_sampler_fixed_8x8_at_most_262144_lab_pixels",
                ],
                "compute_no_viewport",
                "none",
                0,
                0,
            )
        }
        Layout::LinearG01OwnedLab => {
            let resource = |program: &str, name, format, slot| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "pixel".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            let output = |program: &str, name, format, slot| {
                port(
                    name,
                    format,
                    Binding::ProgramRenderTarget {
                        program: program.into(),
                        slot,
                    },
                )
            };
            let f = "R32G32B32A32_FLOAT";
            let u = "R8G8B8A8_UNORM";
            (
                "gge.reference.owned-g01-split-linear-display",
                vec![
                    resource(
                        "tone_linear_neutral_ps",
                        "owned_scene_linear_rec709_hdr",
                        f,
                        0,
                    ),
                    resource(
                        "tone_linear_auto_ps",
                        "same_current_scene_linear_rec709_hdr",
                        f,
                        0,
                    ),
                    resource("tone_linear_auto_ps", "actual_current_exposure_meter", f, 1),
                    resource(
                        "linear_encode_ps",
                        "actual_current_tone_linear_or_graded_display_rec709",
                        f,
                        0,
                    ),
                    resource(
                        "linear_hud_encode_ps",
                        "actual_current_tone_linear_or_graded_display_rec709",
                        f,
                        0,
                    ),
                    resource("linear_hud_encode_ps", "explicit_current_encoded_hud", u, 1),
                ],
                vec![
                    output(
                        "tone_linear_neutral_ps",
                        "display_linear_rec709_original_alpha_or_invalid_sentinel",
                        f,
                        0,
                    ),
                    output(
                        "tone_linear_auto_ps",
                        "display_linear_rec709_original_alpha_or_invalid_sentinel",
                        f,
                        0,
                    ),
                    output(
                        "linear_encode_ps",
                        "single_encoded_display_or_transparent_diagnostic",
                        u,
                        0,
                    ),
                    output(
                        "linear_encode_ps",
                        "paired_current_validity_0_or_1",
                        "R32_UINT",
                        1,
                    ),
                    output(
                        "linear_hud_encode_ps",
                        "single_encoded_hud_composite_or_transparent_diagnostic",
                        u,
                        0,
                    ),
                    output(
                        "linear_hud_encode_ps",
                        "paired_current_validity_0_or_1",
                        "R32_UINT",
                        1,
                    ),
                ],
                vec![
                    "explicit_current_owned_hdr_neutral_or_exact_current_auto_meter",
                    "original_neutral_curve_pre_transfer_f4_raw_alpha",
                    "closed_current_tone_optional_grade_final_lineage",
                    "hud_decode_only_for_partial_display_linear_source_over",
                    "single_scene_encode_final_nearest_even_alpha_raw_hud_endpoints",
                    "full_invalid_tone_negative_alpha_sentinel_not_retained_bytes",
                    "paired_encoded_and_r32_uint_current_validity_exports",
                    "invalid_marker_zero_not_a_valid_display_receipt",
                    "no_old_g01_partial_profile_or_game_authority",
                ],
                "origin_zero_source_extent",
                "off",
                0,
                0,
            )
        }
        Layout::SpatialAaOwnedLab => {
            let program = "owned_spatial_aa_cs";
            let f = "R32G32B32A32_FLOAT";
            let field = |name, format, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        slot: 0,
                        program: program.into(),
                        offset_bytes,
                    },
                )
            };
            (
                "gge.reference.owned-display-linear-spatial-aa",
                vec![
                    port(
                        "owned_post_tone_map_display_linear_rec709",
                        f,
                        Binding::ProgramResource {
                            stage: "compute".into(),
                            slot: 0,
                            program: program.into(),
                        },
                    ),
                    field("threshold_strength_reserved", "FLOAT4", 0),
                    field("extent_reserved", "UINT4", 16),
                ],
                vec![port(
                    "edge_smoothed_display_linear_rec709_original_alpha",
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot: 0,
                    },
                )],
                vec![
                    "explicit_post_tone_map_display_linear_rec709_before_transfer",
                    "qualified_actual_inbounds_3x3_raw_valid_luma",
                    "oblique_sobel_and_actual_axial_bracketing_contrast_gate",
                    "bounded_convex_symmetric_cross_normal_blend_no_history",
                    "off_or_zero_or_no_3x3_original_no_optional_work",
                    "border_flat_straight_invalid_and_inactive_raw_original_alpha",
                    "no_exposure_tone_mapping_transfer_hud_or_game_authority",
                    "compute_b0_32_bytes_8x8_at_most_262144_lab_pixels",
                ],
                "compute_no_viewport",
                "none",
                0,
                0,
            )
        }
        Layout::DofOwnedLab => {
            let program = "owned_dof_cs";
            let f = "R32G32B32A32_FLOAT";
            let mut inputs: Vec<_> = [
                (
                    "explicit_current_owned_post_tone_display_linear_pretransfer_prehud",
                    f,
                ),
                ("exact_current_native_forward_d32_depth", "R32_FLOAT"),
            ]
            .into_iter()
            .enumerate()
            .map(|(slot, (name, format))| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot: slot as u8,
                    },
                )
            })
            .collect();
            for (name, format, offset_bytes) in [
                ("actual_current_projection_near_far_tan_xy", "FLOAT4", 0),
                (
                    "focus_metres_aperture_proxy_px_metres_max_radius_zero",
                    "FLOAT4",
                    16,
                ),
                ("extent_reserved_zero", "UINT4", 32),
            ] {
                inputs.push(port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        program: program.into(),
                        slot: 0,
                        offset_bytes,
                    },
                ));
            }
            let outputs = vec![port(
                "current_display_linear_defocus_original_alpha",
                f,
                Binding::ProgramUav {
                    program: program.into(),
                    slot: 0,
                },
            )];
            (
                "gge.reference.dof-owned-lab",
                inputs,
                outputs,
                vec![
                    "explicit_current_owned_display_depth_pair_native_identity",
                    "actual_forward_metric_depth_bounded_signed_inverse_depth_defocus",
                    "at_most_16_unique_in_range_axial_diagonal_disk_taps",
                    "same_side_metric_coc_and_discrete_supercover_depth_continuity",
                    "receiver_and_neighbor_coc_support_same_raw_alpha",
                    "convex_current_color_original_focus_sky_nohit_alpha_off",
                    "no_history_old_marker_hdr_bokeh_game_or_measured_timing",
                ],
                "compute_no_viewport",
                "current_owned_metric_depth_display_linear_defocus",
                0,
                0,
            )
        }
        Layout::LensOpticsOwnedLab => {
            let program = "owned_lens_optics_cs";
            let f = "R32G32B32A32_FLOAT";
            let mut inputs = vec![port(
                "explicit_current_owned_post_tone_display_linear_pretransfer_prehud",
                f,
                Binding::ProgramResource {
                    stage: "compute".into(),
                    program: program.into(),
                    slot: 0,
                },
            )];
            for (name, format, offset_bytes) in [
                (
                    "vignette_strength_lateral_dispersion_pixels_reserved_zero",
                    "FLOAT4",
                    0,
                ),
                ("extent_reserved_zero", "UINT4", 16),
            ] {
                inputs.push(port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        program: program.into(),
                        slot: 0,
                        offset_bytes,
                    },
                ));
            }
            (
                "gge.reference.lens-optics-owned-lab",
                inputs,
                vec![port(
                    "current_display_linear_lens_finish_original_alpha",
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot: 0,
                    },
                )],
                vec![
                    "explicit_current_owned_display_linear_canonical_native_source_identity",
                    "aspect_correct_pixel_center_sensor_diagonal_cos_fourth_bounded_gain",
                    "paired_lateral_red_blue_bounded_displacement_green_unshifted",
                    "positive_weight_current_bilinear_footprints_in_bounds_valid_same_raw_alpha",
                    "reject_entire_aberration_pair_on_missing_tap_no_edge_clamping",
                    "raw_no_change_tiny_original_alpha_and_zero_off_preservation",
                    "no_transfer_history_old_marker_calibrated_lens_game_or_measured_timing",
                ],
                "compute_no_viewport",
                "current_owned_display_linear_lens_finish",
                0,
                0,
            )
        }
        Layout::SharpenOwnedLab => {
            let program = "owned_sharpen_cs";
            let f = "R32G32B32A32_FLOAT";
            let field = |name, format, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        slot: 0,
                        program: program.into(),
                        offset_bytes,
                    },
                )
            };
            (
                "gge.reference.owned-display-linear-sharpen",
                vec![
                    port(
                        "owned_post_tone_map_display_linear_rec709",
                        f,
                        Binding::ProgramResource {
                            stage: "compute".into(),
                            slot: 0,
                            program: program.into(),
                        },
                    ),
                    field("threshold_strength_reserved", "FLOAT4", 0),
                    field("extent_reserved", "UINT4", 16),
                ],
                vec![port(
                    "contrast_sharpened_display_linear_rec709_original_alpha",
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot: 0,
                    },
                )],
                vec![
                    "explicit_post_tone_map_display_linear_rec709_before_transfer",
                    "qualified_actual_inbounds_3x3_raw_valid_luma",
                    "normalized_gaussian_1_2_1_cross_luma_highpass",
                    "bounded_neutral_delta_local_luma_extrema_contrast_eighth_gamut",
                    "off_or_zero_or_no_3x3_original_no_optional_work",
                    "border_flat_hard_step_invalid_and_inactive_raw_original_alpha",
                    "no_exposure_tone_mapping_transfer_hud_or_game_authority",
                    "compute_b0_32_bytes_8x8_at_most_262144_lab_pixels",
                ],
                "compute_no_viewport",
                "none",
                0,
                0,
            )
        }
        Layout::ColorGradeOwnedLab => {
            let program = "owned_color_grade_cs";
            let f = "R32G32B32A32_FLOAT";
            let field = |name, format, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        slot: 0,
                        program: program.into(),
                        offset_bytes,
                    },
                )
            };
            (
                "gge.reference.owned-display-linear-color-grade",
                vec![
                    port(
                        "owned_post_tone_map_display_linear_rec709",
                        f,
                        Binding::ProgramResource {
                            stage: "compute".into(),
                            slot: 0,
                            program: program.into(),
                        },
                    ),
                    field("white_balance_gains_and_saturation", "FLOAT4", 0),
                    field("contrast_reserved", "FLOAT4", 16),
                    field("extent_reserved", "UINT4", 32),
                ],
                vec![port(
                    "graded_display_linear_rec709_original_alpha",
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot: 0,
                    },
                )],
                vec![
                    "explicit_post_tone_map_display_linear_rec709_before_transfer",
                    "bounded_rgb_gains_saturation_monotone_contrast",
                    "uniform_peak_then_common_chroma_gamut_compression",
                    "off_or_neutral_original_no_optional_work",
                    "raw_original_alpha_and_unqualified_pixel_fallback",
                    "no_exposure_tone_mapping_transfer_hud_or_game_authority",
                    "compute_b0_48_bytes",
                    "fixed_work_8x8_at_most_262144_lab_pixels",
                ],
                "compute_no_viewport",
                "none",
                0,
                0,
            )
        }
        Layout::BloomOwnedLab => {
            let f = "R32G32B32A32_FLOAT";
            let resource = |program: &str, name, slot| {
                port(
                    name,
                    f,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            let field = |program: &str, name, format, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        slot: 0,
                        program: program.into(),
                        offset_bytes,
                    },
                )
            };
            let uav = |program: &str, name| {
                port(
                    name,
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot: 0,
                    },
                )
            };
            let mut in_ports = vec![
                resource("bloom_extract_cs", "owned_pre_tone_map_hdr_original", 0),
                resource(
                    "bloom_horizontal_cs",
                    "extracted_ceil_half_bright_rgb_reserved_zero",
                    0,
                ),
                resource("bloom_vertical_cs", "horizontal_half_rgb_reserved_zero", 0),
                resource("bloom_compose_cs", "same_owned_hdr_original", 0),
                resource("bloom_compose_cs", "vertical_half_rgb_reserved_zero", 1),
            ];
            for program in [
                "bloom_extract_cs",
                "bloom_horizontal_cs",
                "bloom_vertical_cs",
                "bloom_compose_cs",
            ] {
                in_ports.push(field(
                    program,
                    "threshold_knee_strength_reserved",
                    "FLOAT4",
                    0,
                ));
                in_ports.push(field(program, "full_extent_radius_reserved", "UINT4", 16));
            }
            (
                "gge.reference.owned-hdr-natural-bloom",
                in_ports,
                vec![
                    uav(
                        "bloom_extract_cs",
                        "extracted_ceil_half_bright_rgb_reserved_zero",
                    ),
                    uav("bloom_horizontal_cs", "horizontal_half_rgb_reserved_zero"),
                    uav("bloom_vertical_cs", "vertical_half_rgb_reserved_zero"),
                    uav(
                        "bloom_compose_cs",
                        "bounded_hdr_original_plus_bloom_original_alpha",
                    ),
                ],
                vec![
                    "explicit_owned_pre_tone_map_scene_linear_rec709_hdr",
                    "finite_unit_alpha_hdr_rgb_0_to_64_rec709_soft_knee",
                    "ceil_half_exact_in_bounds_2x2_extraction",
                    "normalized_separable_triangular_half_radius_1_to_3_edge_clamp",
                    "center_aligned_bilinear_half_upsample_bounded_add",
                    "off_or_zero_strength_original_no_optional_work",
                    "raw_alpha_inactive_channel_and_unqualified_pixel_fallback",
                    "same_original_and_exact_current_four_stage_lineage",
                    "compute_b0_32_bytes_8x8_full_extent_at_most_262144_pixels",
                    "no_tone_mapping_transfer_hud_or_game_authority",
                ],
                "compute_no_viewport",
                "none",
                0,
                0,
            )
        }
        Layout::MaterialOwnedLab => {
            let program = "material_lighting_cs";
            let f = "R32G32B32A32_FLOAT";
            let d = "R32_FLOAT";
            let resource = |name, format, slot| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            let field = |name, format, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        slot: 0,
                        program: program.into(),
                        offset_bytes,
                    },
                )
            };
            let uav = |name, slot| {
                port(
                    name,
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot,
                    },
                )
            };
            (
                "gge.reference.owned-material-lighting-lab",
                vec![
                    resource("owned_original_linear", f, 0),
                    resource("native_metric_d32_depth", d, 1),
                    resource("native_world_normal", f, 2),
                    resource("explicit_dielectric_metal_skin_mask", f, 3),
                    resource("known_linear_albedo", f, 4),
                    resource("known_owned_prior_direct", f, 5),
                    resource("known_owned_prior_ambient", f, 6),
                    resource("explicit_thin_skin_transmission_profile", f, 7),
                    field("metric_projection", "FLOAT4", 0),
                    field("unit_light_and_strength", "FLOAT4", 16),
                    field("direct_radiance_reserved", "FLOAT4", 32),
                    field("ambient_irradiance_reserved", "FLOAT4", 48),
                    field("extent_reserved", "UINT4", 64),
                ],
                vec![
                    uav("material_adjusted_linear_original_alpha", 0),
                    uav("bounded_owned_direct_target", 1),
                    uav("bounded_owned_ambient_target", 2),
                    uav("class_light_facing_view_facing_valid", 3),
                ],
                vec![
                    "explicit_dielectric_conductor_skin_material_authority",
                    "native_metric_depth_and_native_world_normal",
                    "bounded_single_scatter_ggx_smith_schlick_energy_partition",
                    "explicit_thin_skin_diffuse_transmission_proxy_no_inferred_skin",
                    "raw_safe_owned_direct_ambient_decomposition",
                    "no_inferred_environment_or_unclassified_relighting",
                    "original_alpha_raw_inactive_channels_and_unknown_source_fallback",
                    "fixed_work_no_sampling_loop_8x8_at_most_262144_lab_pixels",
                    "compute_b0_80_bytes",
                    "off_or_zero_strength_original_no_optional_work",
                    "no_game_character_material_or_physical_timing_claim",
                ],
                "compute_no_viewport",
                "actual_native_forward_d32_geometry_only",
                0,
                0,
            )
        }
        Layout::MaterialClearCoatOwnedLab => {
            let program = "material_clear_coat_cs";
            let f = "R32G32B32A32_FLOAT";
            let d = "R32_FLOAT";
            let resource = |name, format, slot| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            let field = |name, format, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        slot: 0,
                        program: program.into(),
                        offset_bytes,
                    },
                )
            };
            let uav = |name, slot| {
                port(
                    name,
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot,
                    },
                )
            };
            (
                "gge.reference.owned-material-clear-coat-lab",
                vec![
                    resource("owned_original_linear", f, 0),
                    resource("native_metric_d32_depth", d, 1),
                    resource("native_world_normal", f, 2),
                    resource("explicit_dielectric_metal_skin_mask", f, 3),
                    resource("known_linear_albedo", f, 4),
                    resource("known_owned_prior_direct", f, 5),
                    resource("known_owned_prior_ambient", f, 6),
                    resource("explicit_thin_skin_transmission_profile", f, 7),
                    resource(
                        "explicit_owned_clear_coat_weight_roughness_reserved_valid",
                        f,
                        8,
                    ),
                    field("metric_projection", "FLOAT4", 0),
                    field("unit_light_and_strength", "FLOAT4", 16),
                    field("direct_radiance_reserved", "FLOAT4", 32),
                    field("ambient_irradiance_reserved", "FLOAT4", 48),
                    field("extent_reserved", "UINT4", 64),
                ],
                vec![
                    uav("material_adjusted_linear_original_alpha", 0),
                    uav("bounded_owned_direct_target", 1),
                    uav("bounded_owned_ambient_target", 2),
                    uav("class_light_facing_view_facing_valid", 3),
                ],
                vec![
                    "explicit_dielectric_conductor_skin_material_authority",
                    "native_metric_depth_and_native_world_normal",
                    "bounded_single_scatter_ggx_smith_schlick_energy_partition",
                    "explicit_clear_coat_dielectric_conductor_only_zero_mask_original_brdf",
                    "coverage_partition_two_interface_fresnel_transmission_separate_ggx_lobe",
                    "approximate_diffuse_ambient_transmission_no_environment_specular",
                    "explicit_thin_skin_diffuse_transmission_proxy_no_inferred_skin",
                    "raw_safe_owned_direct_ambient_decomposition",
                    "no_inferred_environment_or_unclassified_relighting",
                    "original_alpha_raw_inactive_channels_and_unknown_source_fallback",
                    "fixed_work_no_sampling_loop_8x8_at_most_262144_lab_pixels",
                    "compute_b0_80_bytes",
                    "off_or_zero_strength_original_no_optional_work",
                    "no_game_character_material_or_physical_timing_claim",
                ],
                "compute_no_viewport",
                "actual_native_forward_d32_geometry_only",
                0,
                0,
            )
        }
        Layout::SkinDiffusionOwnedLab => {
            let baseline = "material_lighting_cs";
            let diffusion = "skin_diffusion_cs";
            let f = "R32G32B32A32_FLOAT";
            let d = "R32_FLOAT";
            let resource = |name, format, program: &str, slot| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            let field = |name, format, program: &str, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        program: program.into(),
                        slot: 0,
                        offset_bytes,
                    },
                )
            };
            let uav = |name, program: &str, slot| {
                port(
                    name,
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot,
                    },
                )
            };
            let mut inputs = vec![
                resource("owned_original_linear", f, baseline, 0),
                resource("native_metric_d32_depth", d, baseline, 1),
                resource("native_world_normal", f, baseline, 2),
                resource("explicit_dielectric_metal_skin_mask", f, baseline, 3),
                resource("known_linear_albedo", f, baseline, 4),
                resource("known_owned_prior_direct", f, baseline, 5),
                resource("known_owned_prior_ambient", f, baseline, 6),
                resource("explicit_thin_skin_transmission_profile", f, baseline, 7),
                resource("actual_current_baseline_color", f, diffusion, 0),
                resource("actual_current_baseline_direct", f, diffusion, 1),
                resource("actual_current_baseline_ambient", f, diffusion, 2),
                resource("actual_current_baseline_diagnostic", f, diffusion, 3),
                resource("owned_original_linear", f, diffusion, 4),
                resource("native_metric_d32_depth", d, diffusion, 5),
                resource("native_world_normal", f, diffusion, 6),
                resource("explicit_dielectric_metal_skin_mask", f, diffusion, 7),
                resource("known_linear_albedo", f, diffusion, 8),
                resource("explicit_thin_skin_transmission_profile", f, diffusion, 9),
                resource(
                    "explicit_skin_region_integer_id_reserved_reserved_valid",
                    f,
                    diffusion,
                    10,
                ),
            ];
            for (name, format, offset) in [
                ("metric_projection", "FLOAT4", 0),
                ("unit_light_and_strength", "FLOAT4", 16),
                ("direct_radiance_reserved", "FLOAT4", 32),
                ("ambient_irradiance_reserved", "FLOAT4", 48),
                ("extent_reserved", "UINT4", 64),
            ] {
                inputs.push(field(name, format, baseline, offset));
                inputs.push(field(name, format, diffusion, offset));
            }
            inputs.push(field(
                "metric_diffusion_radius_reserved_zero",
                "FLOAT4",
                diffusion,
                80,
            ));
            let outputs = vec![
                uav("actual_current_baseline_color", baseline, 0),
                uav("actual_current_baseline_direct", baseline, 1),
                uav("actual_current_baseline_ambient", baseline, 2),
                uav("actual_current_baseline_diagnostic", baseline, 3),
                uav("owned_skin_diffused_color_original_alpha", diffusion, 0),
                uav(
                    "bounded_owned_direct_target_diffused_skin_share_only",
                    diffusion,
                    1,
                ),
                uav("raw_actual_baseline_ambient", diffusion, 2),
                uav("raw_actual_baseline_diagnostic", diffusion, 3),
            ];
            (
                "gge.reference.owned-skin-diffusion-lab",
                inputs,
                outputs,
                vec![
                    "actual_current_same_owned_eight_material_inputs_and_explicit_region_native_d32",
                    "paired_private_80_96_b0_current_exact_prefix_and_actual_four_transient_baseline_outputs",
                    "explicit_bounded_integer_region_valid_same_class_profile_and_roughness",
                    "eight_unique_in_bounds_metric_endpoints_same_region_symmetric_surface_plane_and_normal",
                    "convex_bounded_known_thin_skin_direct_share_only_no_specular_ambient_blur",
                    "effective_bounded_direct_target_delta_applied_to_actual_old_color_at_original_strength",
                    "raw_no_support_zero_wrong_class_or_invalid_alpha_ambient_diagnostic_baseline_preserved",
                    "zero_radius_uses_unchanged_material_v1_off_is_original_no_additional_dispatch",
                    "8x8_compute_groups_at_most_262144_lab_pixels_no_game_occlusion_or_timing_claim",
                ],
                "compute_no_viewport",
                "actual_native_forward_d32_geometry_only",
                0,
                0,
            )
        }
        Layout::MaterialSpotlightOwnedLab => {
            let baseline = "material_lighting_cs";
            let spotlight = "material_spotlight_cs";
            let f = "R32G32B32A32_FLOAT";
            let d = "R32_FLOAT";
            let resource = |name, format, program: &str, slot| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            let field = |name, format, program: &str, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        program: program.into(),
                        slot: 0,
                        offset_bytes,
                    },
                )
            };
            let uav = |name, program: &str, slot| {
                port(
                    name,
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot,
                    },
                )
            };
            let mut inputs = vec![
                resource(
                    "owned_original_linear_excluding_keyed_light",
                    f,
                    baseline,
                    0,
                ),
                resource("native_metric_d32_depth", d, baseline, 1),
                resource("native_world_normal", f, baseline, 2),
                resource("explicit_dielectric_metal_skin_mask", f, baseline, 3),
                resource("known_linear_albedo", f, baseline, 4),
                resource(
                    "known_owned_prior_direct_excluding_keyed_light",
                    f,
                    baseline,
                    5,
                ),
                resource(
                    "known_owned_prior_ambient_excluding_keyed_light",
                    f,
                    baseline,
                    6,
                ),
                resource("explicit_thin_skin_transmission_profile", f, baseline, 7),
                resource("actual_current_baseline_color", f, spotlight, 0),
                resource("actual_current_baseline_direct", f, spotlight, 1),
                resource("actual_current_baseline_ambient", f, spotlight, 2),
                resource("actual_current_baseline_diagnostic", f, spotlight, 3),
                resource(
                    "owned_original_linear_excluding_keyed_light",
                    f,
                    spotlight,
                    4,
                ),
                resource("native_metric_d32_depth", d, spotlight, 5),
                resource("native_world_normal", f, spotlight, 6),
                resource("explicit_dielectric_metal_skin_mask", f, spotlight, 7),
                resource("known_linear_albedo", f, spotlight, 8),
                resource("explicit_thin_skin_transmission_profile", f, spotlight, 9),
                resource(
                    "explicit_same_keyed_light_receiver_visibility_reserved_reserved_valid",
                    f,
                    spotlight,
                    10,
                ),
            ];
            for (name, format, offset) in [
                ("metric_projection", "FLOAT4", 0),
                ("unit_light_and_strength", "FLOAT4", 16),
                ("direct_radiance_reserved", "FLOAT4", 32),
                ("ambient_irradiance_reserved", "FLOAT4", 48),
                ("extent_reserved", "UINT4", 64),
            ] {
                inputs.push(field(name, format, baseline, offset));
                inputs.push(field(name, format, spotlight, offset));
            }
            inputs.push(field(
                "camera_relative_world_spot_position_range_metres",
                "FLOAT4",
                spotlight,
                80,
            ));
            inputs.push(field("unit_forward_outer_cosine", "FLOAT4", spotlight, 96));
            inputs.push(field(
                "bounded_incident_scale_inner_cosine",
                "FLOAT4",
                spotlight,
                112,
            ));
            let outputs = vec![
                uav("actual_current_baseline_color", baseline, 0),
                uav("actual_current_baseline_direct", baseline, 1),
                uav("actual_current_baseline_ambient", baseline, 2),
                uav("actual_current_baseline_diagnostic", baseline, 3),
                uav("owned_spotlight_color_original_alpha", spotlight, 0),
                uav(
                    "bounded_owned_direct_target_keyed_light_added_once",
                    spotlight,
                    1,
                ),
                uav("raw_actual_baseline_ambient", spotlight, 2),
                uav("raw_actual_baseline_diagnostic", spotlight, 3),
            ];
            (
                "gge.reference.owned-material-spotlight-lab",
                inputs,
                outputs,
                vec![
                    "explicit_same_keyed_light_excluded_from_entire_original_and_both_old_components",
                    "actual_current_same_owned_eight_material_inputs_and_explicit_keyed_visibility_native_d32",
                    "paired_private_80_128_b0_current_exact_prefix_and_actual_four_transient_baseline_outputs",
                    "bounded_camera_relative_spot_cone_near_range_and_inverse_square_incident_scale",
                    "qualified_current_dielectric_conductor_direct_ggx_only_no_skin_clearcoat_or_ambient_readd",
                    "effective_rounded_positive_direct_target_delta_applied_to_actual_old_color_at_original_strength",
                    "raw_no_support_zero_wrong_class_or_invalid_alpha_ambient_diagnostic_baseline_preserved",
                    "zero_intensity_uses_unchanged_material_v1_off_is_original_no_additional_dispatch",
                    "8x8_compute_groups_at_most_262144_lab_pixels_no_game_occlusion_or_timing_claim",
                ],
                "compute_no_viewport",
                "actual_native_forward_d32_geometry_only",
                0,
                0,
            )
        }
        Layout::WaterOwnedLab => {
            let program = "water_wetness_cs";
            let f = "R32G32B32A32_FLOAT";
            let d = "R32_FLOAT";
            let resource = |name, format, slot| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            let field = |name, format, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        slot: 0,
                        program: program.into(),
                        offset_bytes,
                    },
                )
            };
            let uav = |name, slot| {
                port(
                    name,
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot,
                    },
                )
            };
            (
                "gge.reference.owned-water-wetness-lab",
                vec![
                    resource("owned_original_linear", f, 0),
                    resource("actual_owned_surface_depth", d, 1),
                    resource("explicit_owned_surface_normal", f, 2),
                    resource("explicit_dry_wettable_water_material", f, 3),
                    resource("known_diffuse_component", f, 4),
                    resource("native_visible_background_depth", d, 5),
                    resource("native_visible_background_normal", f, 6),
                    resource("native_visible_background_radiance", f, 7),
                    field("metric_projection", "FLOAT4", 0),
                    field("trace_thickness_water_wetness", "FLOAT4", 16),
                    field("absorption_rgb_reserved", "FLOAT4", 32),
                    field("unit_sun_reserved", "FLOAT4", 48),
                    field("sun_radiance_reserved", "FLOAT4", 64),
                    field("extent_steps_refinement", "UINT4", 80),
                ],
                vec![
                    uav("owned_water_wetness_linear_original_alpha", 0),
                    uav("actual_reflection_hit_xy_depth_path", 1),
                    uav("actual_transmission_hit_xy_depth_path", 2),
                    uav("lane_fresnel_or_wetness_actual_samples_valid", 3),
                ],
                vec![
                    "explicit_owned_water_surface_wettable_dry_material",
                    "two_bounded_visible_screen_space_rays_snell_schlick_absorption",
                    "no_offscreen_inferred_sky_or_unqualified_background",
                    "known_diffuse_and_directional_sun_only_wetness",
                    "continuous_owned_weather_wetness_zero_parameter_anchor",
                    "16_32_64_coarse_steps_plus_five_refinement_per_ray",
                    "8x8_compute_groups_at_most_262144_lab_pixels",
                    "compute_b0_96_bytes",
                    "dry_or_unknown_or_unqualified_hit_exact_original",
                    "no_game_water_mask_weather_or_physical_timing_claim",
                ],
                "compute_no_viewport",
                "native_depth_clear_is_not_known_background",
                0,
                0,
            )
        }
        Layout::WaterDetailFoamOwnedLab => {
            let program = "water_detail_foam_cs";
            let f = "R32G32B32A32_FLOAT";
            let d = "R32_FLOAT";
            let resource = |name, format, slot| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            let field = |name, format, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        slot: 0,
                        program: program.into(),
                        offset_bytes,
                    },
                )
            };
            let uav = |name, slot| {
                port(
                    name,
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot,
                    },
                )
            };
            (
                "gge.reference.owned-water-detail-foam-lab",
                vec![
                    resource("owned_original_linear", f, 0),
                    resource("actual_owned_surface_depth", d, 1),
                    resource("explicit_owned_surface_normal", f, 2),
                    resource("explicit_dry_wettable_water_material", f, 3),
                    resource("known_diffuse_component", f, 4),
                    resource("native_visible_background_depth", d, 5),
                    resource("native_visible_background_normal", f, 6),
                    resource("native_visible_background_radiance", f, 7),
                    resource(
                        "explicit_owned_water_world_detail_normal_foam_coverage",
                        f,
                        8,
                    ),
                    field("metric_projection", "FLOAT4", 0),
                    field("trace_thickness_water_wetness", "FLOAT4", 16),
                    field("absorption_rgb_reserved", "FLOAT4", 32),
                    field("unit_sun_reserved", "FLOAT4", 48),
                    field("sun_radiance_reserved", "FLOAT4", 64),
                    field("extent_steps_refinement", "UINT4", 80),
                ],
                vec![
                    uav("owned_water_wetness_linear_original_alpha", 0),
                    uav("actual_reflection_hit_xy_depth_path", 1),
                    uav("actual_transmission_hit_xy_depth_path", 2),
                    uav("lane_fresnel_or_wetness_actual_samples_valid", 3),
                ],
                vec![
                    "explicit_owned_water_surface_wettable_dry_material",
                    "two_bounded_visible_screen_space_rays_snell_schlick_absorption",
                    "same_facing_unit_detail_normal_geometric_offsets_opposite_ray_hemispheres",
                    "explicit_owner_foam_coverage_native_local_clearance_guard_known_sun_lambert_partition",
                    "raw_zero_detail_original_water_wetness_brdf_no_wave_displacement",
                    "no_offscreen_inferred_sky_or_unqualified_background",
                    "known_diffuse_and_directional_sun_only_wetness",
                    "continuous_owned_weather_wetness_zero_parameter_anchor",
                    "16_32_64_coarse_steps_plus_five_refinement_per_ray",
                    "8x8_compute_groups_at_most_262144_lab_pixels",
                    "compute_b0_96_bytes",
                    "dry_or_unknown_or_unqualified_hit_exact_original",
                    "no_game_water_mask_weather_or_physical_timing_claim",
                ],
                "compute_no_viewport",
                "native_depth_clear_is_not_known_background",
                0,
                0,
            )
        }
        Layout::WaterMediumOwnedLab => {
            let baseline = "water_detail_foam_cs";
            let medium = "water_medium_cs";
            let f = "R32G32B32A32_FLOAT";
            let d = "R32_FLOAT";
            let resource = |name, format, program: &str, slot| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            let field = |name, format, program: &str, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        program: program.into(),
                        slot: 0,
                        offset_bytes,
                    },
                )
            };
            let uav = |name, program: &str, slot| {
                port(
                    name,
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot,
                    },
                )
            };
            let mut inputs = vec![
                resource("owned_original_linear", f, baseline, 0),
                resource("actual_owned_surface_depth", d, baseline, 1),
                resource("explicit_owned_surface_normal", f, baseline, 2),
                resource("explicit_dry_wettable_water_material", f, baseline, 3),
                resource("known_diffuse_component", f, baseline, 4),
                resource("native_visible_background_depth", d, baseline, 5),
                resource("native_visible_background_normal", f, baseline, 6),
                resource("native_visible_background_radiance", f, baseline, 7),
                resource(
                    "explicit_owned_water_world_detail_normal_foam_coverage",
                    f,
                    baseline,
                    8,
                ),
                resource("actual_current_baseline_color", f, medium, 0),
                resource("actual_current_baseline_reflection_hit", f, medium, 1),
                resource("actual_current_baseline_transmission_hit", f, medium, 2),
                resource("actual_current_baseline_diagnostic", f, medium, 3),
                resource("owned_original_linear", f, medium, 4),
                resource("native_visible_background_depth", d, medium, 5),
                resource("native_visible_background_radiance", f, medium, 6),
                resource(
                    "explicit_owned_water_world_detail_normal_foam_coverage",
                    f,
                    medium,
                    7,
                ),
                resource("explicit_dry_wettable_water_material", f, medium, 8),
            ];
            for (name, format, offset) in [
                ("metric_projection", "FLOAT4", 0),
                ("trace_thickness_water_wetness", "FLOAT4", 16),
                ("absorption_rgb_reserved", "FLOAT4", 32),
                ("unit_sun_reserved", "FLOAT4", 48),
                ("sun_radiance_reserved", "FLOAT4", 64),
                ("extent_steps_refinement", "UINT4", 80),
            ] {
                inputs.push(field(name, format, baseline, offset));
                inputs.push(field(name, format, medium, offset));
            }
            inputs.push(field(
                "scattering_rgb_per_meter_reserved_zero",
                "FLOAT4",
                medium,
                96,
            ));
            inputs.push(field(
                "known_medium_source_radiance_reserved_zero",
                "FLOAT4",
                medium,
                112,
            ));
            let outputs = vec![
                uav("actual_current_baseline_color", baseline, 0),
                uav("actual_current_baseline_reflection_hit", baseline, 1),
                uav("actual_current_baseline_transmission_hit", baseline, 2),
                uav("actual_current_baseline_diagnostic", baseline, 3),
                uav("owned_water_medium_color_original_alpha", medium, 0),
                uav("raw_actual_reflection_hit", medium, 1),
                uav("raw_actual_transmission_hit", medium, 2),
                uav("raw_actual_baseline_diagnostic", medium, 3),
            ];
            (
                "gge.reference.owned-water-medium-lab",
                inputs,
                outputs,
                vec![
                    "actual_current_same_owned_nine_distinct_native_inputs_and_old_detail_foam_writer",
                    "paired_private_96_128_b0_current_exact_prefix_and_actual_four_transient_baseline_outputs",
                    "known_dual_hit_visible_background_d32_metric_concordance_no_retrace",
                    "explicit_rgb_scattering_coefficient_and_known_effective_in_water_source",
                    "stable_bounded_single_scattering_proxy_with_old_fresnel_foam_coverage_and_water_strength",
                    "raw_zero_scatter_lane_full_foam_dry_wet_miss_invalid_baseline_and_original_alpha_preserved",
                    "all_zero_scattering_uses_old_detail_foam_route_no_extra_dispatch",
                    "8x8_compute_groups_at_most_262144_lab_pixels_no_game_inputs_or_physical_timing",
                ],
                "compute_no_viewport",
                "native_depth_clear_is_not_known_background",
                0,
                0,
            )
        }
        Layout::FogReducedOwnedLab => {
            let seed = "fog_reduced_seed_cs";
            let resolve = "fog_reduced_resolve_cs";
            let f = "R32G32B32A32_FLOAT";
            let d = "R32_FLOAT";
            let resource = |program: &str, name, format, slot| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            let field = |program: &str, name, format, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        slot: 0,
                        program: program.into(),
                        offset_bytes,
                    },
                )
            };
            let uav = |program: &str, name, slot| {
                port(
                    name,
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot,
                    },
                )
            };
            let mut reads = Vec::new();
            for program in [seed, resolve] {
                reads.extend([
                    resource(program, "owned_composed_original", f, 0),
                    resource(program, "owned_linear_background", f, 1),
                    resource(program, "native_forward_d32_back_depth", d, 2),
                    resource(program, "explicit_straight_front_coverage", f, 3),
                    resource(program, "authored_native_front_depth", d, 4),
                    resource(program, "explicit_geometry_sky_front_valid_mask", f, 5),
                    field(program, "metric_projection", "FLOAT4", 0),
                    field(program, "camera_origin_max_distance", "FLOAT4", 16),
                    field(program, "density_height_base_anisotropy", "FLOAT4", 32),
                    field(program, "unit_sun_reserved", "FLOAT4", 48),
                    field(program, "sun_radiance_reserved", "FLOAT4", 64),
                    field(program, "ambient_radiance_reserved", "FLOAT4", 80),
                    field(program, "medium_tint_reserved", "FLOAT4", 96),
                    field(program, "extent_steps_reserved", "UINT4", 112),
                ]);
            }
            reads.extend([
                resource(
                    resolve,
                    "private_current_half_scatter_rgb_transmission",
                    f,
                    6,
                ),
                resource(resolve, "private_current_half_raw_depth_class_count", f, 7),
            ]);
            (
                "gge.reference.owned-fog-reduced-lab",
                reads,
                vec![
                    uav(seed, "private_current_half_scatter_rgb_transmission", 0),
                    uav(seed, "private_current_half_raw_depth_class_count", 1),
                    uav(resolve, "fog_integrated_color_original_alpha", 0),
                    uav(resolve, "current_distances_and_approximate_transmission", 1),
                    uav(resolve, "actual_full_segments_coverage_valid_reuse", 2),
                ],
                vec![
                    "same_six_current_scene_sources_same_private_128_byte_controls",
                    "coherent_ceil_half_2x2_exact_raw_depth_known_class_no_front",
                    "seed_actual_even_pixel_ray_and_exact_low_high_depth_bits",
                    "normalized_bilinear_only_on_matching_positive_current_taps",
                    "exact_old_full_per_pixel_fallback_and_raw_alpha",
                    "8x8_compute_groups_at_most_262144_lab_pixels",
                    "old_full_integration_on_front_mixed_or_unknown_regions",
                    "off_or_zero_effective_density_original_no_optional_work",
                    "no_old_one_stage_fog_marker_no_history_no_game_or_timing_claim",
                ],
                "compute_no_viewport",
                "native_depth_clear_requires_explicit_sky_mask",
                0,
                0,
            )
        }
        Layout::FogLocalOwnedLab => {
            let baseline = "fog_volume_cs";
            let local = "fog_local_emission_cs";
            let f = "R32G32B32A32_FLOAT";
            let d = "R32_FLOAT";
            let resource = |name, format, program: &str, slot| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            let field = |name, format, program: &str, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        slot: 0,
                        program: program.into(),
                        offset_bytes,
                    },
                )
            };
            let uav = |name, program: &str, slot| {
                port(
                    name,
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot,
                    },
                )
            };
            let mut inputs = vec![
                resource("owned_composed_original", f, baseline, 0),
                resource("owned_linear_background", f, baseline, 1),
                resource("native_forward_d32_back_depth", d, baseline, 2),
                resource("explicit_straight_front_coverage", f, baseline, 3),
                resource("authored_native_front_depth", d, baseline, 4),
                resource("explicit_geometry_sky_front_valid_mask", f, baseline, 5),
                resource("actual_current_old_fog_color", f, local, 0),
                resource(
                    "actual_current_old_metric_distances_transmittances",
                    f,
                    local,
                    1,
                ),
                resource(
                    "actual_current_old_segments_front_coverage_valid",
                    f,
                    local,
                    2,
                ),
            ];
            for (name, format, offset) in [
                ("metric_projection", "FLOAT4", 0),
                ("camera_origin_max_distance", "FLOAT4", 16),
                ("density_height_base_anisotropy", "FLOAT4", 32),
                ("unit_sun_reserved", "FLOAT4", 48),
                ("sun_radiance_reserved", "FLOAT4", 64),
                ("ambient_radiance_reserved", "FLOAT4", 80),
                ("medium_tint_reserved", "FLOAT4", 96),
                ("extent_steps_reserved", "UINT4", 112),
            ] {
                inputs.push(field(name, format, baseline, offset));
                inputs.push(field(name, format, local, offset));
            }
            inputs.push(field(
                "owned_world_emitter_center_radius_metres",
                "FLOAT4",
                local,
                128,
            ));
            inputs.push(field(
                "bounded_local_medium_source_radiance_reserved_zero",
                "FLOAT4",
                local,
                144,
            ));
            (
                "gge.reference.owned-fog-local-emission-lab",
                inputs,
                vec![
                    uav("actual_current_old_fog_color", baseline, 0),
                    uav(
                        "actual_current_old_metric_distances_transmittances",
                        baseline,
                        1,
                    ),
                    uav(
                        "actual_current_old_segments_front_coverage_valid",
                        baseline,
                        2,
                    ),
                    uav("local_fog_emission_composite_raw_old_alpha", local, 0),
                    uav("actual_local_segments_entry_exit_front_coverage", local, 1),
                ],
                vec![
                    "explicit_owned_current_weather_camera_six_native_scene_roles_and_local_source",
                    "actual_unchanged_old_native_fog_writer_three_current_only_outputs",
                    "paired_private_b0_128_160_and_closed_same_holder_lineage",
                    "bounded_actual_sphere_visible_interval_clipped_opaque_or_known_sky_front_depth",
                    "analytic_clamped_exponential_height_optical_depth_stable_opacity",
                    "16_local_midpoint_radial_source_samples_plus_at_most_one_front_split",
                    "convex_explicit_front_coverage_no_support_raw_old_color_alpha",
                    "zero_local_source_selects_literal_old_fog_fog_off_empty_original",
                    "no_external_point_light_shadow_game_inputs_or_measured_timing",
                ],
                "compute_no_viewport",
                "actual_current_clipped_visible_local_medium_only",
                0,
                0,
            )
        }
        Layout::FogDensityOwnedLab => {
            let baseline = "fog_volume_cs";
            let local = "fog_local_density_cs";
            let f = "R32G32B32A32_FLOAT";
            let d = "R32_FLOAT";
            let resource = |name, format, program: &str, slot| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            let field = |name, format, program: &str, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        slot: 0,
                        program: program.into(),
                        offset_bytes,
                    },
                )
            };
            let uav = |name, program: &str, slot| {
                port(
                    name,
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot,
                    },
                )
            };
            let mut inputs = vec![
                resource("owned_composed_original", f, baseline, 0),
                resource("owned_linear_background", f, baseline, 1),
                resource("native_forward_d32_back_depth", d, baseline, 2),
                resource("explicit_straight_front_coverage", f, baseline, 3),
                resource("authored_native_front_depth", d, baseline, 4),
                resource("explicit_geometry_sky_front_valid_mask", f, baseline, 5),
                resource("actual_current_old_fog_color", f, local, 0),
                resource(
                    "actual_current_old_metric_distances_transmittances",
                    f,
                    local,
                    1,
                ),
                resource(
                    "actual_current_old_segments_front_coverage_valid",
                    f,
                    local,
                    2,
                ),
                resource("same_current_composed_original", f, local, 3),
                resource("same_current_linear_background", f, local, 4),
                resource("same_current_straight_front_coverage", f, local, 5),
            ];
            for (name, format, offset) in [
                ("metric_projection", "FLOAT4", 0),
                ("camera_origin_max_distance", "FLOAT4", 16),
                ("density_height_base_anisotropy", "FLOAT4", 32),
                ("unit_sun_reserved", "FLOAT4", 48),
                ("sun_radiance_reserved", "FLOAT4", 64),
                ("ambient_radiance_reserved", "FLOAT4", 80),
                ("medium_tint_reserved", "FLOAT4", 96),
                ("extent_steps_reserved", "UINT4", 112),
            ] {
                inputs.push(field(name, format, baseline, offset));
                inputs.push(field(name, format, local, offset));
            }
            inputs.push(field(
                "owned_world_density_center_radius_metres",
                "FLOAT4",
                local,
                128,
            ));
            inputs.push(field(
                "bounded_local_peak_extinction_per_metre_reserved_zero",
                "FLOAT4",
                local,
                144,
            ));
            (
                "gge.reference.owned-fog-density-lab",
                inputs,
                vec![
                    uav("actual_current_old_fog_color", baseline, 0),
                    uav(
                        "actual_current_old_metric_distances_transmittances",
                        baseline,
                        1,
                    ),
                    uav(
                        "actual_current_old_segments_front_coverage_valid",
                        baseline,
                        2,
                    ),
                    uav("local_fog_density_composite_raw_old_alpha", local, 0),
                    uav("actual_local_back_front_tau_coverage_valid", local, 1),
                ],
                vec![
                    "explicit_owned_current_weather_camera_six_native_scene_roles_and_local_density",
                    "actual_unchanged_old_native_fog_writer_three_current_only_outputs",
                    "paired_private_b0_128_160_and_closed_same_holder_lineage",
                    "bounded_actual_sphere_visible_interval_clipped_opaque_or_known_sky_front_depth",
                    "positive_three_node_quadrature_of_squared_radial_density_relative_chord",
                    "actual_native_transmittance_same_source_signed_layer_delta_stable_opacity",
                    "explicit_endpoint_or_convex_front_coverage_no_support_raw_old_color_alpha",
                    "zero_local_density_selects_literal_old_fog_fog_off_empty_original",
                    "no_external_point_light_shadow_game_inputs_or_measured_timing",
                ],
                "compute_no_viewport",
                "actual_current_clipped_visible_local_medium_only",
                0,
                0,
            )
        }
        Layout::FogOwnedLab => {
            let program = "fog_volume_cs";
            let f = "R32G32B32A32_FLOAT";
            let d = "R32_FLOAT";
            let resource = |name, format, slot| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            let field = |name, format, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        slot: 0,
                        program: program.into(),
                        offset_bytes,
                    },
                )
            };
            let uav = |name, slot| {
                port(
                    name,
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot,
                    },
                )
            };
            (
                "gge.reference.owned-fog-lab",
                vec![
                    resource("owned_composed_original", f, 0),
                    resource("owned_linear_background", f, 1),
                    resource("native_forward_d32_back_depth", d, 2),
                    resource("explicit_straight_front_coverage", f, 3),
                    resource("authored_native_front_depth", d, 4),
                    resource("explicit_geometry_sky_front_valid_mask", f, 5),
                    field("metric_projection", "FLOAT4", 0),
                    field("camera_origin_max_distance", "FLOAT4", 16),
                    field("density_height_base_anisotropy", "FLOAT4", 32),
                    field("unit_sun_reserved", "FLOAT4", 48),
                    field("sun_radiance_reserved", "FLOAT4", 64),
                    field("ambient_radiance_reserved", "FLOAT4", 80),
                    field("medium_tint_reserved", "FLOAT4", 96),
                    field("extent_steps_reserved", "UINT4", 112),
                ],
                vec![
                    uav("fog_integrated_color_original_alpha", 0),
                    uav("metric_distances_transmittances", 1),
                    uav("actual_segments_front_coverage_valid", 2),
                ],
                vec![
                    "explicit_owned_weather_solar_light_authority_and_density",
                    "metric_depth_or_known_sky_horizon",
                    "beer_lambert_height_density_bounded_henyey_greenstein_single_scattering",
                    "explicit_front_layer_depth_and_coverage_no_inferred_transparency",
                    "exact_composed_original_and_raw_alpha",
                    "8x8_compute_groups_at_most_262144_lab_pixels",
                    "16_32_64_midpoint_steps_plus_at_most_one_front_split",
                    "compute_b0_128_bytes",
                    "off_or_zero_effective_density_original_no_optional_work",
                    "no_game_weather_depth_or_physical_timing_claim",
                ],
                "compute_no_viewport",
                "native_depth_clear_requires_explicit_sky_mask",
                0,
                0,
            )
        }
        Layout::WeatherLightLab => {
            let program = "weather_light_cs";
            let f = "R32G32B32A32_FLOAT";
            let d = "R32_FLOAT";
            let resource = |name, format, slot| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            let field = |name, format, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        slot: 0,
                        program: program.into(),
                        offset_bytes,
                    },
                )
            };
            let uav = |name, slot| {
                port(
                    name,
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot,
                    },
                )
            };
            (
                "gge.reference.weather-light-lab",
                vec![
                    resource("owned_linear_base", f, 0),
                    resource("owned_direct_component", f, 1),
                    resource("owned_ambient_component", f, 2),
                    resource("owned_sky_component", f, 3),
                    resource("explicit_geometry_sky_valid_mask", f, 4),
                    resource("native_forward_d32_depth", d, 5),
                    field("direct_rgb_coefficient_reserved", "FLOAT4", 0),
                    field("ambient_rgb_coefficient_reserved", "FLOAT4", 16),
                    field("sky_rgb_coefficient_reserved", "FLOAT4", 32),
                    field("extent_reserved", "UINT4", 48),
                ],
                vec![
                    uav("weather_component_adjusted_linear_base_alpha", 0),
                    uav("valid_lane_changed_diagnostic", 1),
                ],
                vec![
                    "explicit_owned_simulation_clock_solar_weather_authority",
                    "six_closed_weather_modes_six_cyclic_solar_anchors",
                    "continuously_interrupted_weather_profile_from_exact_current_coefficients",
                    "raw_exact_component_decomposition",
                    "known_geometry_and_sky_separate_no_unknown_lighting_or_hud",
                    "preserve_unclassified_emissive_alpha_raw_inactive",
                    "8x8_compute_groups_at_most_262144_lab_pixels",
                    "compute_b0_64_bytes",
                    "off_or_unknown_original_no_optional_work",
                    "no_game_weather_inference_or_exposure_fog_precipitation_or_performance_claim",
                ],
                "compute_no_viewport",
                "native_depth_clear_requires_explicit_sky_mask",
                0,
                0,
            )
        }
        Layout::ContactDiskOwnedLab => {
            let program = "contact_disk_cs";
            let f = "R32G32B32A32_FLOAT";
            let resource = |name, format, slot| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            let field = |name, format, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        program: program.into(),
                        slot: 0,
                        offset_bytes,
                    },
                )
            };
            let output = |name, slot| {
                port(
                    name,
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot,
                    },
                )
            };
            (
                "gge.reference.owned-contact-angular-disk",
                vec![
                    resource("actual_current_native_d32_receiver_caster", "R32_FLOAT", 0),
                    resource("actual_current_world_normal_valid", f, 1),
                    resource("explicit_receiver_caster_mask", f, 2),
                    resource("explicit_owned_known_disk_direct_component", f, 3),
                    resource("owned_original_linear_base", f, 4),
                    field("near_far_tan_half_fov_xy", "FLOAT4", 0),
                    field("known_toward_light_unit_xyz_strength", "FLOAT4", 16),
                    field("metric_reach_thickness_reserved_zero", "FLOAT4", 32),
                    field("extent_exact_16_coarse_4_refine", "UINT4", 48),
                    field(
                        "known_disk_unit_tangent_xyz_angular_radius_tangent",
                        "FLOAT4",
                        64,
                    ),
                ],
                vec![
                    output(
                        "private_current_disk_visibility_min_effective_blocker_distance_valid",
                        0,
                    ),
                    output(
                        "actual_coarse_refinement_accepted_blocker_rays_attempted_rays",
                        1,
                    ),
                ],
                vec![
                    "explicit_oriented_finite_angular_light_disk_no_inferred_environment",
                    "four_equal_symmetric_samples_fixed_denominator_even_unknown_or_offscreen",
                    "bounded_16_coarse_one_four_probe_refinement_per_ray",
                    "actual_qualified_distinct_opaque_caster_and_metric_band",
                    "known_direct_only_composite_raw_other_light_alpha",
                    "private_current_80_byte_controls_exact_native_submission",
                    "cold_only_no_directional_history_or_world_shadow_map",
                    "off_or_zero_strength_original_effective_zero_radius_old_directional",
                    "8x8_compute_groups_at_most_262144_lab_pixels",
                    "no_game_inputs_or_real_performance_claim",
                ],
                "compute_no_viewport",
                "actual_metric_forward_receiver_caster",
                0,
                0,
            )
        }
        Layout::ContactReliefOwnedLab => {
            let program = "contact_relief_cs";
            let f = "R32G32B32A32_FLOAT";
            let resource = |name, format, slot| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            let field = |name, format, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        program: program.into(),
                        slot: 0,
                        offset_bytes,
                    },
                )
            };
            let output = |name, slot| {
                port(
                    name,
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot,
                    },
                )
            };
            (
                "gge.reference.owned-contact-material-relief",
                vec![
                    resource("owned_current_pre_relief_linear_base", f, 0),
                    resource("explicit_owned_known_unshadowed_direct_component", f, 1),
                    resource("actual_current_native_d32_receiver", "R32_FLOAT", 2),
                    resource("actual_current_world_normal_valid", f, 3),
                    resource("actual_owned_authorized_relief_receiver_mask", f, 4),
                    resource("actual_current_right_handed_chart_tangent_valid", f, 5),
                    resource(
                        "actual_current_continuous_chart_coord_integer_region_valid",
                        f,
                        6,
                    ),
                    resource(
                        "separate_owner_opaque_height_atlas_raw_height_region_valid_reserved",
                        f,
                        7,
                    ),
                    field("near_far_tan_half_fov_xy", "FLOAT4", 0),
                    field("known_toward_light_unit_xyz_strength", "FLOAT4", 16),
                    field("metric_reach_height_scale_cell_u_v_metres", "FLOAT4", 32),
                    field("metric_bias_reserved_zero", "FLOAT4", 48),
                    field("current_extent_separate_atlas_extent", "UINT4", 64),
                ],
                vec![
                    output("current_relief_direct_only_bounded_composite_raw_alpha", 0),
                    output(
                        "actual_traversed_positive_width_cells_hit_t_visibility_accepted",
                        1,
                    ),
                ],
                vec![
                    "actual_same_current_native_raster_d32_normal_receiver_tangent_chart_writer",
                    "explicit_owner_opaque_heightfield_not_inferred_normal_map_or_displaced_geometry",
                    "exact_current_canonical_base_direct_atlas_pins_private_80_byte_controls",
                    "qualified_right_handed_local_chart_and_metric_direct_light",
                    "bounded_16_positive_width_dda_cells_exact_ties_actual_interior_probe",
                    "unknown_malformed_or_other_region_before_real_hit_aborts_unshadowed",
                    "known_direct_only_preserve_represented_residual_raw_other_lighting_alpha",
                    "off_or_zero_strength_height_original_no_optional_work_no_old_marker",
                    "8x8_compute_groups_at_most_262144_lab_pixels_separate_atlas_at_most_256_square",
                    "no_game_inputs_or_physical_displacement_or_performance_claim",
                ],
                "compute_no_viewport",
                "actual_current_metric_material_chart_receiver",
                0,
                0,
            )
        }
        Layout::WeatherAtmosphereOwnedLab => {
            let program = "weather_atmosphere_cs";
            let f = "R32G32B32A32_FLOAT";
            let d = "R32_FLOAT";
            let resource = |name, format, slot| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            let field = |name, format, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        slot: 0,
                        program: program.into(),
                        offset_bytes,
                    },
                )
            };
            let uav = |name, slot| {
                port(
                    name,
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot,
                    },
                )
            };
            (
                "gge.reference.weather-atmosphere-owned-lab",
                vec![
                    resource("owned_linear_base", f, 0),
                    resource("owned_direct_component", f, 1),
                    resource("owned_ambient_component", f, 2),
                    resource("owned_unscattered_boundary_sky_component", f, 3),
                    resource("explicit_geometry_sky_valid_mask", f, 4),
                    resource("native_forward_d32_depth", d, 5),
                    resource("owned_upper_hemisphere_sky_ray_coverage", f, 6),
                    field("direct_rgb_coefficient_reserved", "FLOAT4", 0),
                    field("ambient_rgb_coefficient_reserved", "FLOAT4", 16),
                    field("sky_rgb_coefficient_reserved", "FLOAT4", 32),
                    field("extent_reserved", "UINT4", 48),
                    field("sun_direction_rayleigh_density", "FLOAT4", 64),
                    field("sun_irradiance_mie_density", "FLOAT4", 80),
                    field("ambient_radiance_reserved", "FLOAT4", 96),
                ],
                vec![
                    uav("weather_component_adjusted_linear_base_alpha", 0),
                    uav("valid_lane_changed_diagnostic", 1),
                ],
                vec![
                    "explicit_owned_simulation_clock_solar_weather_authority",
                    "six_closed_weather_modes_six_cyclic_solar_anchors",
                    "continuously_interrupted_weather_profile_from_exact_current_coefficients",
                    "raw_exact_component_decomposition",
                    "known_geometry_and_sky_separate_no_unknown_lighting_or_hud",
                    "preserve_unclassified_emissive_alpha_raw_inactive",
                    "8x8_compute_groups_at_most_262144_lab_pixels",
                    "compute_b0_112_bytes",
                    "explicit_unscattered_sky_boundary_current_ray_no_geometry_airlight",
                    "bounded_finite_column_rayleigh_mie_phase_known_sun_ambient_only",
                    "raw_zero_ray_or_density_original_component_branch",
                    "off_or_unknown_original_no_optional_work",
                    "no_game_weather_inference_or_exposure_fog_precipitation_or_performance_claim",
                ],
                "compute_no_viewport",
                "native_depth_clear_requires_explicit_sky_mask",
                0,
                0,
            )
        }
        Layout::WeatherSolarDiskOwnedLab => {
            let program = "weather_solar_disk_cs";
            let f = "R32G32B32A32_FLOAT";
            let d = "R32_FLOAT";
            let resource = |name, format, slot| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            let field = |name, format, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        slot: 0,
                        program: program.into(),
                        offset_bytes,
                    },
                )
            };
            let uav = |name, slot| {
                port(
                    name,
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot,
                    },
                )
            };
            (
                "gge.reference.weather-solar-disk-owned-lab",
                vec![
                    resource(
                        "explicit_owner_sunless_original_visible_sky_including_residual",
                        f,
                        0,
                    ),
                    resource("owned_direct_component", f, 1),
                    resource("owned_ambient_component", f, 2),
                    resource(
                        "explicit_owner_sunless_unscattered_boundary_component",
                        f,
                        3,
                    ),
                    resource("explicit_geometry_sky_valid_mask", f, 4),
                    resource("native_forward_d32_depth", d, 5),
                    resource("owned_upper_hemisphere_sky_ray_coverage", f, 6),
                    resource("actual_current_native_old_atmosphere_reference_color", f, 7),
                    resource("actual_current_native_old_atmosphere_diagnostic", f, 8),
                    field("direct_rgb_coefficient_reserved", "FLOAT4", 0),
                    field("ambient_rgb_coefficient_reserved", "FLOAT4", 16),
                    field("sky_rgb_coefficient_reserved", "FLOAT4", 32),
                    field("extent_reserved", "UINT4", 48),
                    field("sun_direction_rayleigh_density", "FLOAT4", 64),
                    field("sun_irradiance_mie_density", "FLOAT4", 80),
                    field("ambient_radiance_reserved", "FLOAT4", 96),
                    field(
                        "explicit_disk_boundary_radiance_rgb_reserved",
                        "FLOAT4",
                        112,
                    ),
                    field(
                        "authored_inner_outer_squared_chord_support_reserved",
                        "FLOAT4",
                        128,
                    ),
                ],
                vec![uav(
                    "bounded_current_authored_solar_disk_linear_color_raw_alpha",
                    0,
                )],
                vec![
                    "explicit_current_owner_sunless_original_visible_sky_and_boundary_no_inferred_rgb",
                    "sealed_same_current_actual_all_seven_native_input_pins_d32_capability",
                    "private_exact_old112_new144_pair_and_actual_old_reference_writer",
                    "raw_actual_native_sky_diagnostic_and_current_clear_depth_unit_positive_coverage",
                    "explicit_separate_incident_boundary_radiance_not_old_directional_irradiance",
                    "normalized_actual_ray_sun_squared_chord_stable_smooth_support",
                    "same_old_finite_optical_column_and_horizon_visibility_sky_coefficient_once",
                    "positive_representable_bounded_hdr_increase_only_raw_unchanged_alpha",
                    "zero_disk_literal_old_atmosphere_off_original_no_old_markers_no_game_or_timing",
                ],
                "compute_no_viewport",
                "native_depth_clear_requires_explicit_sky_mask",
                0,
                0,
            )
        }
        Layout::ContactOwnedLab => {
            let trace = "contact_trace_cs";
            let resolve = "contact_temporal_cs";
            let composite = "contact_composite_cs";
            let resource = |name, format, program: &str, slot| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            let field = |name, format, program: &str, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        slot: 0,
                        program: program.into(),
                        offset_bytes,
                    },
                )
            };
            let uav = |name, program: &str, slot| {
                port(
                    name,
                    "R32G32B32A32_FLOAT",
                    Binding::ProgramUav {
                        program: program.into(),
                        slot,
                    },
                )
            };
            let f = "R32G32B32A32_FLOAT";
            let d = "R32_FLOAT";
            let mut inputs = vec![
                resource("native_forward_d32_depth", d, trace, 0),
                resource("world_normal_valid", f, trace, 1),
                resource("explicit_receiver_caster_valid_mask", f, trace, 2),
                resource("owned_exact_direct_light", f, trace, 3),
                resource("owned_base", f, trace, 4),
                field("projection_near_far_tan_xy", "FLOAT4", trace, 0),
                field("known_toward_light_unit_xyz_strength", "FLOAT4", trace, 16),
                field("metric_radius_thickness_reserved", "FLOAT4", trace, 32),
                field("extent_coarse_refinement", "UINT4", trace, 48),
            ];
            for (name, format, slot) in [
                ("fresh_visibility_distance_valid", f, 0),
                ("current_blocker_texel_depth_valid", f, 1),
                ("current_depth", d, 2),
                ("current_normal", f, 3),
                ("current_receiver_caster_mask", f, 4),
                ("motion_status_if_admitted", f, 5),
                ("previous_shadow_if_admitted", f, 6),
                ("previous_blocker_if_admitted", f, 7),
                ("previous_depth_if_admitted", d, 8),
                ("previous_normal_if_admitted", f, 9),
                ("previous_mask_if_admitted", f, 10),
            ] {
                inputs.push(resource(name, format, resolve, slot));
            }
            for (name, format, offset) in [
                ("projection_near_far_tan_xy", "FLOAT4", 0),
                ("current_origin_weight", "FLOAT4", 16),
                ("previous_origin_reserved", "FLOAT4", 32),
                ("extent_history_reserved", "UINT4", 48),
            ] {
                inputs.push(field(name, format, resolve, offset));
            }
            for (name, slot) in [
                ("owned_base", 0),
                ("owned_exact_direct_light", 1),
                ("explicit_receiver_caster_mask", 2),
                ("resolved_visibility", 3),
            ] {
                inputs.push(resource(name, f, composite, slot));
            }
            (
                "gge.reference.contact-owned-lab",
                inputs,
                vec![
                    uav("fresh_visibility_distance_valid", trace, 0),
                    uav("current_blocker_texel_depth_valid", trace, 1),
                    uav("actual_coarse_refinement_hit_diagnostic", trace, 2),
                    uav("resolved_visibility_current_distance_valid", resolve, 0),
                    uav("history_weight_receiver_pixel_reason", resolve, 1),
                    uav(
                        "owned_direct_only_contact_shadow_preserved_alpha",
                        composite,
                        0,
                    ),
                ],
                vec![
                    "owned_static_geometry_forward_perspective_fixed_axes",
                    "native_d32_normals_explicit_receiver_caster_and_known_directional_light",
                    "8x8_compute_groups_at_most_262144_pixels",
                    "bounded_metric_16_32_64_samples_4_same_caster_refinement",
                    "actual_screen_visible_masked_contact_blocker_only_no_offscreen_guess",
                    "compute_b0_trace_64_temporal_64_bytes",
                    "dual_actual_receiver_blocker_motion_depth_normal_mask_rejection",
                    "no_prior_shadow_on_current_lit_same_surface_clamp",
                    "exact_distinct_native_views_master_off_original",
                    "known_direct_light_only_preserve_other_lighting_alpha",
                    "no_game_inputs_or_real_performance_claim",
                ],
                "compute_no_viewport",
                "forward_metric_contact_blocker_screen_depth",
                0,
                0,
            )
        }
        Layout::DiffuseHierarchyOwnedLab => {
            let program = "diffuse_hierarchy_gather_cs";
            let f = "R32G32B32A32_FLOAT";
            let mut inputs: Vec<_> = [
                ("native_forward_d32_depth", "R32_FLOAT"),
                ("world_normal_valid", f),
                ("exact_owned_direct_radiance_only", f),
                ("explicit_diffuse_albedo", f),
                ("explicit_sky_radiance_mask", f),
                ("current_range2", f),
                ("current_range4", f),
                ("current_range8", f),
            ]
            .into_iter()
            .enumerate()
            .map(|(slot, (name, format))| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot: slot as u8,
                    },
                )
            })
            .collect();
            for (name, format, offset_bytes) in [
                ("projection_near_far_tan_xy", "FLOAT4", 0),
                ("metric_radius_thickness_bounce_sky_strength", "FLOAT4", 16),
                ("extent_directions_rings", "UINT4", 32),
            ] {
                inputs.push(port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        program: program.into(),
                        slot: 0,
                        offset_bytes,
                    },
                ));
            }
            let outputs = [
                "fresh_diffuse_bounce_rgb_support",
                "fresh_sky_rgb_support",
                "bounce_support_sky_support_blocked_zero",
                "omitted_visibility_loads_hierarchy_probes_actual_visibility_loads_zero",
            ]
            .into_iter()
            .enumerate()
            .map(|(slot, name)| {
                port(
                    name,
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot: slot as u8,
                    },
                )
            })
            .collect();
            (
                "gge.reference.owned-diffuse-hierarchy",
                inputs,
                outputs,
                vec![
                    "compute_b0_48_bytes_t0_to_7_u0_to_3_8x8",
                    "same_current_forward_d32_and_sealed_three_level_metric_ranges",
                    "exact_three_interior_discrete_projections_strict_front_opaque_proof",
                    "fallback_original_depth_explicit_sky_thickness",
                    "independent_bounce_sky_support_blocked_unchanged",
                    "cold_only_no_mixed_warm_history_no_inferred_sky",
                    "actual_load_counts_not_gpu_time",
                ],
                "compute_no_viewport",
                "forward_metric_diffuse_segment_visibility",
                0,
                0,
            )
        }
        Layout::DiffuseSpatialOwnedLab => {
            let program = "diffuse_spatial_cs";
            let f = "R32G32B32A32_FLOAT";
            let mut inputs: Vec<_> = [
                ("current_resolved_diffuse_bounce_rgb_support", f),
                ("current_resolved_sky_rgb_support", f),
                ("exact_current_native_forward_d32_depth", "R32_FLOAT"),
                ("current_world_normal_valid", f),
                ("current_explicit_diffuse_albedo", f),
            ]
            .into_iter()
            .enumerate()
            .map(|(slot, (name, format))| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot: slot as u8,
                    },
                )
            })
            .collect();
            for (name, format, offset_bytes) in [
                ("projection_near_far_tan_xy", "FLOAT4", 0),
                ("extent_current_enabled_lanes_reserved", "UINT4", 16),
            ] {
                inputs.push(port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        program: program.into(),
                        slot: 0,
                        offset_bytes,
                    },
                ));
            }
            let outputs = [
                "filtered_diffuse_bounce_rgb_current_support",
                "filtered_sky_rgb_current_support",
                "accepted_bounce_taps_sky_taps_actual_changed_lane_bits_zero",
            ]
            .into_iter()
            .enumerate()
            .map(|(slot, name)| {
                port(
                    name,
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot: slot as u8,
                    },
                )
            })
            .collect();
            (
                "gge.reference.owned-diffuse-spatial",
                inputs,
                outputs,
                vec![
                    "compute_b0_32_bytes_t0_to_4_u0_to_2_8x8",
                    "exact_current_joint_gather_resolve_geometry_projection_lane_mask",
                    "positive_current_receiver_support_and_exact_albedo_symmetric_depth_normal_plane_continuity",
                    "bounded_convex_independent_rgb_spatial_support_no_miss_resurrection",
                    "raw_inactive_channels_and_center_support_preserved",
                    "separate_filtered_scratch_never_original_temporal_history",
                    "no_inferred_game_offscreen_radiance_or_timing_claim",
                ],
                "compute_no_viewport",
                "forward_metric_current_same_receiver",
                0,
                0,
            )
        }
        Layout::HemisphereAmbientOwnedLab => {
            let program = "hemisphere_ambient_cs";
            let f = "R32G32B32A32_FLOAT";
            let mut inputs: Vec<_> = [
                ("owned_original_linear_with_known_prior_ambient", f),
                ("actual_current_native_forward_d32", "R32_FLOAT"),
                ("explicit_current_world_normal_valid", f),
                ("explicit_current_owned_diffuse_albedo_valid", f),
                (
                    "actual_known_additive_prior_ambient_component_reserved_zero",
                    f,
                ),
                (
                    "explicit_current_normal_specific_upper_lower_cosine_visibility_reserved_valid",
                    f,
                ),
            ]
            .into_iter()
            .enumerate()
            .map(|(slot, (name, format))| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot: slot as u8,
                    },
                )
            })
            .collect();
            for (name, format, offset_bytes) in [
                ("metric_projection_near_far_tan_xy", "FLOAT4", 0),
                (
                    "known_upper_uniform_incident_radiance_rgb_reserved",
                    "FLOAT4",
                    16,
                ),
                (
                    "known_lower_uniform_incident_radiance_rgb_reserved",
                    "FLOAT4",
                    32,
                ),
                ("explicit_strength_reserved_zero", "FLOAT4", 48),
                ("extent_reserved_zero", "UINT4", 64),
            ] {
                inputs.push(port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        program: program.into(),
                        slot: 0,
                        offset_bytes,
                    },
                ));
            }
            let outputs = [
                "owned_linear_color_replaced_ambient_original_alpha",
                "actual_current_hemisphere_target_ambient_rgb_reserved",
                "actual_upper_cosine_weight_upper_lower_visibility_valid",
            ]
            .into_iter()
            .enumerate()
            .map(|(slot, name)| {
                port(
                    name,
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot: slot as u8,
                    },
                )
            })
            .collect();
            (
                "gge.reference.owned-hemisphere-ambient-lab",
                inputs,
                outputs,
                vec![
                    "exact_current_owned_six_distinct_native_inputs_and_known_original_prior_ambient_pair",
                    "native_d32_front_receiver_fixed_axis_world_y_up_normal_albedo_no_sky_inference",
                    "explicit_uniform_upper_lower_incident_radiance_cosine_convolved_lambert_hemisphere",
                    "explicit_current_normal_specific_cosine_weighted_availability_not_ao",
                    "bounded_known_ambient_only_replacement_no_bounce_specular_or_direct_feedback",
                    "raw_inactive_channels_and_original_alpha_preserved_invalid_geometry_or_authority_original",
                    "off_or_zero_strength_original_no_optional_work_no_history_or_combined_old_sky_lane",
                    "compute_b0_80_bytes_t0_to_5_u0_to_2_8x8_at_most_262144_lab_pixels",
                    "no_inferred_game_offscreen_visibility_or_physical_timing_claim",
                ],
                "compute_no_viewport",
                "native_clear_depth_is_not_a_receiver",
                0,
                0,
            )
        }
        Layout::HorizonAoOwnedLab => {
            let program = "ao_horizon_cs";
            let f = "R32G32B32A32_FLOAT";
            let mut inputs: Vec<_> = [
                ("owned_original_linear_with_known_unoccluded_ambient", f),
                ("actual_current_native_forward_d32", "R32_FLOAT"),
                ("explicit_current_world_normal_valid", f),
                (
                    "actual_known_additive_unoccluded_diffuse_ambient_reserved_zero",
                    f,
                ),
            ]
            .into_iter()
            .enumerate()
            .map(|(slot, (name, format))| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot: slot as u8,
                    },
                )
            })
            .collect();
            for (name, format, offset_bytes) in [
                ("metric_projection_near_far_tan_xy", "FLOAT4", 0),
                (
                    "radius_metres_elevation_bias_strength_reserved_zero",
                    "FLOAT4",
                    16,
                ),
                ("extent_fixed_eight_directions_four_rings", "UINT4", 32),
            ] {
                inputs.push(port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        program: program.into(),
                        slot: 0,
                        offset_bytes,
                    },
                ));
            }
            let outputs = [
                "owned_linear_color_only_known_diffuse_ambient_occluded_original_alpha",
                "actual_visibility_positive_candidate_taps_positive_tangent_sectors_valid",
            ]
            .into_iter()
            .enumerate()
            .map(|(slot, name)| {
                port(
                    name,
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot: slot as u8,
                    },
                )
            })
            .collect();
            (
                "gge.reference.owned-horizon-ao-lab",
                inputs,
                outputs,
                vec![
                    "exact_current_owned_four_distinct_native_inputs_and_known_unoccluded_diffuse_ambient_pair",
                    "native_d32_front_receiver_fixed_axis_current_world_normal_no_sky_or_offscreen_inference",
                    "bounded_metric_eight_screen_directions_four_rings",
                    "actual_receiver_tangent_azimuth_eight_equal_sectors_max_not_sum_per_sector",
                    "squared_biased_elevation_and_radial_falloff_fixed_sector_denominator",
                    "bounded_known_diffuse_ambient_only_preserved_represented_residual_raw_alpha_no_double_ao",
                    "off_or_zero_strength_original_no_optional_work_no_history_or_combined_old_ao",
                    "compute_b0_48_bytes_t0_to_3_u0_to_1_8x8_at_most_262144_lab_pixels",
                    "horizon_inspired_screen_space_proxy_not_full_gtao_or_physical_timing",
                ],
                "compute_no_viewport",
                "native_clear_depth_is_not_a_receiver",
                0,
                0,
            )
        }
        Layout::DiffuseOwnedLab => {
            let gather = "diffuse_gather_cs";
            let resolve = "diffuse_temporal_cs";
            let composite = "diffuse_composite_cs";
            let resource = |name, format, program: &str, slot| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            let field = |name, format, program: &str, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        slot: 0,
                        program: program.into(),
                        offset_bytes,
                    },
                )
            };
            let uav = |name, program: &str, slot| {
                port(
                    name,
                    "R32G32B32A32_FLOAT",
                    Binding::ProgramUav {
                        program: program.into(),
                        slot,
                    },
                )
            };
            let f = "R32G32B32A32_FLOAT";
            let d = "R32_FLOAT";
            let mut inputs = vec![
                resource("native_forward_d32_depth", d, gather, 0),
                resource("world_normal_valid", f, gather, 1),
                resource("exact_owned_direct_radiance_only", f, gather, 2),
                resource("explicit_diffuse_albedo", f, gather, 3),
                resource("explicit_sky_radiance_mask", f, gather, 4),
                field("projection_near_far_tan_xy", "FLOAT4", gather, 0),
                field(
                    "metric_radius_thickness_bounce_sky_strength",
                    "FLOAT4",
                    gather,
                    16,
                ),
                field("extent_directions_rings", "UINT4", gather, 32),
            ];
            for (name, format, slot) in [
                ("fresh_diffuse_bounce_rgb_support", f, 0),
                ("fresh_sky_rgb_support", f, 1),
                ("current_depth", d, 2),
                ("current_normal", f, 3),
                ("current_albedo", f, 4),
                ("motion_status_if_admitted", f, 5),
                ("previous_bounce_if_admitted", f, 6),
                ("previous_sky_if_admitted", f, 7),
                ("previous_depth_if_admitted", d, 8),
                ("previous_normal_if_admitted", f, 9),
                ("previous_albedo_if_admitted", f, 10),
            ] {
                inputs.push(resource(name, format, resolve, slot));
            }
            for (name, format, offset) in [
                ("projection_near_far_tan_xy", "FLOAT4", 0),
                ("current_origin_weight", "FLOAT4", 16),
                ("previous_origin_reserved", "FLOAT4", 32),
                ("extent_history_lane_mask", "UINT4", 48),
            ] {
                inputs.push(field(name, format, resolve, offset));
            }
            for (name, slot) in [
                ("owned_base_excludes_current_bounce_and_sky", 0),
                ("resolved_diffuse_bounce", 1),
                ("resolved_sky", 2),
            ] {
                inputs.push(resource(name, f, composite, slot));
            }
            (
                "gge.reference.diffuse-owned-lab",
                inputs,
                vec![
                    uav("fresh_bounce_rgb_support", gather, 0),
                    uav("fresh_sky_rgb_support", gather, 1),
                    uav("gather_support_blocked_diagnostic", gather, 2),
                    uav("resolved_bounce_rgb_current_support", resolve, 0),
                    uav("resolved_sky_rgb_current_support", resolve, 1),
                    uav("prior_pixel_and_separate_lane_reason", resolve, 2),
                    uav("owned_diffuse_additions_preserved_base_alpha", composite, 0),
                ],
                vec![
                    "owned_static_geometry_forward_perspective_fixed_axes",
                    "native_d32_normals_explicit_albedo_direct_radiance_sky_mask",
                    "8x8_compute_groups_at_most_262144_pixels",
                    "bounded_metric_8_16_32_taps_three_screen_segment_probes",
                    "two_cosines_metric_distance_and_known_visible_source_only",
                    "explicit_visible_sky_upper_aperture_no_offscreen_fill",
                    "independent_bounce_sky_activation_and_temporal_current_support",
                    "compute_b0_gather_48_temporal_64_bytes",
                    "qualified_receiver_motion_depth_normal_albedo_illumination_and_clamp",
                    "no_prior_when_unqualified_no_feedback",
                    "exact_distinct_native_views_master_off_original",
                    "bounded_hdr_and_exact_alpha_no_game_or_hardware_claim",
                ],
                "compute_no_viewport",
                "forward_metric_gather_and_screen_segment_occlusion",
                0,
                0,
            )
        }
        Layout::SsrHierarchyOwnedLab => {
            let program = "ssr_hierarchy_trace_cs";
            let f = "R32G32B32A32_FLOAT";
            let mut inputs: Vec<_> = [
                ("native_forward_d32_depth", "R32_FLOAT"),
                ("world_normal_valid", f),
                ("owned_material_roughness_reflectivity_valid", f),
                ("owned_unreflected_linear_rgb_alpha", f),
                ("current_range2", f),
                ("current_range4", f),
                ("current_range8", f),
            ]
            .into_iter()
            .enumerate()
            .map(|(slot, (name, format))| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot: slot as u8,
                    },
                )
            })
            .collect();
            for (name, format, offset_bytes) in [
                ("projection_near_far_tan_xy", "FLOAT4", 0),
                ("trace_distance_thickness_strength_reserved", "FLOAT4", 16),
                ("extent_coarse_refinement", "UINT4", 32),
            ] {
                inputs.push(port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        program: program.into(),
                        slot: 0,
                        offset_bytes,
                    },
                ));
            }
            let outputs = [
                "fresh_reflection_rgb_confidence",
                "current_hit_texel_metric_z_valid",
                "omitted_ray_loads_hierarchy_probes_actual_ray_loads_zero",
            ]
            .into_iter()
            .enumerate()
            .map(|(slot, name)| {
                port(
                    name,
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot: slot as u8,
                    },
                )
            })
            .collect();
            (
                "gge.reference.owned-ssr-hierarchy",
                inputs,
                outputs,
                vec![
                    "compute_b0_48_bytes_t0_to_6_u0_to_2_8x8",
                    "same_current_forward_d32_and_sealed_three_level_metric_ranges",
                    "discrete_exact_per_candidate_projection_strict_front_negative_only",
                    "fallback_original_depth_loads_and_five_refinement",
                    "cold_only_no_mixed_warm_history_no_inferred_sky",
                    "actual_load_counts_not_gpu_time",
                ],
                "compute_no_viewport",
                "forward_metric_discrete_reflection",
                0,
                0,
            )
        }
        Layout::SsrFresnelOwnedLab => {
            let program = "ssr_fresnel_composite_cs";
            let f = "R32G32B32A32_FLOAT";
            let mut inputs: Vec<_> = [
                ("current_owned_unreflected_linear_scene", f),
                ("current_owned_roughness_legacy_blend_cap_valid_reserved", f),
                (
                    "actual_current_unweighted_resolved_reflection_rgb_confidence",
                    f,
                ),
                ("current_exact_native_d32_receiver_and_hit", "R32_FLOAT"),
                ("current_exact_world_normal_valid", f),
                ("explicit_current_optical_f0_rgb_raw_valid1", f),
                ("exact_current_nonself_hit_texel_xy_metric_z_valid", f),
            ]
            .into_iter()
            .enumerate()
            .map(|(slot, (name, format))| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot: slot as u8,
                    },
                )
            })
            .collect();
            for (name, format, offset_bytes) in [
                ("same_current_trace_projection", "FLOAT4", 0),
                ("same_current_trace_metric", "FLOAT4", 16),
                ("same_current_trace_extent_steps", "UINT4", 32),
            ] {
                inputs.push(port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        program: program.into(),
                        slot: 0,
                        offset_bytes,
                    },
                ));
            }
            let outputs = vec![port(
                "current_optical_fresnel_linear_composite_original_alpha",
                f,
                Binding::ProgramUav {
                    program: program.into(),
                    slot: 0,
                },
            )];
            (
                "gge.reference.ssr-fresnel-owned-lab",
                inputs,
                outputs,
                vec![
                    "same_actual_current_trace48_resolve64_holder_and_writer_lineage",
                    "actual_nonself_current_hit_and_native_d32_metric_concordance",
                    "explicit_raw_optical_f0_normal_or_zero_no_all_zero_layer",
                    "actual_current_receiver_angle_bounded_schlick_f0_rgb",
                    "legacy_independent_blend_cap_times_current_confidence_times_fresnel_convex",
                    "malformed_optical_matte_or_miss_preserves_original_valid_source_alpha",
                    "f0_and_composite_never_history_no_old_markers_no_game_authority",
                ],
                "compute_no_viewport",
                "current_fixed_axis_receiver_angle_exact_hit_metric",
                0,
                0,
            )
        }
        Layout::SsrEnvironmentOwnedLab => {
            let program = "ssr_environment_composite_cs";
            let f = "R32G32B32A32_FLOAT";
            let mut inputs: Vec<_> = [
                ("current_owned_unreflected_linear_scene", f),
                ("current_owned_roughness_legacy_blend_cap_valid_reserved", f),
                (
                    "actual_current_unweighted_resolved_reflection_rgb_confidence",
                    f,
                ),
                ("current_exact_native_d32_receiver_and_hit", "R32_FLOAT"),
                ("current_exact_world_normal_valid", f),
                ("explicit_current_optical_f0_rgb_raw_valid1", f),
                ("exact_current_nonself_hit_texel_xy_metric_z_valid", f),
                ("actual_current_native_old_fresnel_reference_scratch", f),
            ]
            .into_iter()
            .enumerate()
            .map(|(slot, (name, format))| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot: slot as u8,
                    },
                )
            })
            .collect();
            for (name, format, offset_bytes) in [
                ("same_current_trace_projection", "FLOAT4", 0),
                ("same_current_trace_metric", "FLOAT4", 16),
                ("same_current_trace_extent_steps", "UINT4", 32),
                ("explicit_incident_positive_x_rgb_reserved", "FLOAT4", 48),
                ("explicit_incident_negative_x_rgb_reserved", "FLOAT4", 64),
                ("explicit_incident_positive_y_rgb_reserved", "FLOAT4", 80),
                ("explicit_incident_negative_y_rgb_reserved", "FLOAT4", 96),
                ("explicit_incident_positive_z_rgb_reserved", "FLOAT4", 112),
                ("explicit_incident_negative_z_rgb_reserved", "FLOAT4", 128),
                (
                    "current_authored_environment_strength_reserved",
                    "FLOAT4",
                    144,
                ),
            ] {
                inputs.push(port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        program: program.into(),
                        slot: 0,
                        offset_bytes,
                    },
                ));
            }
            let outputs = vec![port(
                "current_environment_corrected_linear_composite_original_alpha",
                f,
                Binding::ProgramUav {
                    program: program.into(),
                    slot: 0,
                },
            )];
            (
                "gge.reference.ssr-environment-owned-lab",
                inputs,
                outputs,
                vec![
                    "same_actual_current_trace48_resolve64_environment160_holder_and_reference_writer",
                    "actual_native_unweighted_ssr_history_and_same_current_explicit_f0",
                    "explicit_fixed_axis_six_incident_radiance_rows_not_inferred_environment",
                    "canonical_raw_zero_hit_and_signal_no_estimate_not_miss_reason",
                    "remaining_old_trace_strength_roughness_ceiling_minus_actual_confidence",
                    "bounded_directional_squared_weights_roughness_mean_and_convex_differential",
                    "no_contribution_malformed_or_disabled_reference_raw_alpha",
                    "environment_never_history_no_old_markers_no_game_authority",
                ],
                "compute_no_viewport",
                "current_fixed_axis_six_directional_radiance_exact_hit_or_no_estimate",
                0,
                0,
            )
        }
        Layout::SsrSpatialOwnedLab => {
            let program = "ssr_spatial_cs";
            let f = "R32G32B32A32_FLOAT";
            let resource = |name, format, slot| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            (
                "gge.reference.owned-ssr-roughness-spatial",
                vec![
                    resource("actual_current_resolved_reflection", f, 0),
                    resource("same_current_resolve_actual_trace_hit", f, 1),
                    resource("same_current_resolve_native_d32_depth", "R32_FLOAT", 2),
                    resource("same_current_resolve_world_normal", f, 3),
                    resource("same_current_resolve_owned_material", f, 4),
                ],
                vec![port(
                    "roughness_filtered_rgb_actual_center_confidence",
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot: 0,
                    },
                )],
                vec![
                    "bounded_3x3_symmetric_normalized_neighbor_confidence",
                    "owned_current_material_roughness_mirror_exact_no_new_knob",
                    "strict_dual_current_receiver_and_hit_depth_normal_material",
                    "exact_equal_actual_d32_not_inferred_metric_depth",
                    "exact_actual_metric_hit_depth_and_nearby_visible_hit_pixel",
                    "no_current_miss_resurrection_or_offscreen_radiance",
                    "raw_unchanged_rgb_and_actual_center_confidence",
                    "presentation_only_private_factor_not_temporal_history",
                    "8x8_compute_groups_at_most_262144_lab_pixels",
                    "old_ssr_bundle_and_unfiltered_path_unchanged",
                    "no_game_inputs_or_real_performance_claim",
                ],
                "compute_no_viewport",
                "actual_current_receiver_and_hit_geometry",
                0,
                0,
            )
        }
        Layout::SsrOwnedLab => {
            let trace = "ssr_trace_cs";
            let resolve = "ssr_temporal_cs";
            let composite = "ssr_composite_cs";
            let resource = |name, format, program: &str, slot| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            let field = |name, format, program: &str, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        slot: 0,
                        program: program.into(),
                        offset_bytes,
                    },
                )
            };
            let uav = |name, program: &str, slot| {
                port(
                    name,
                    "R32G32B32A32_FLOAT",
                    Binding::ProgramUav {
                        program: program.into(),
                        slot,
                    },
                )
            };
            let f = "R32G32B32A32_FLOAT";
            let d = "R32_FLOAT";
            let mut inputs = vec![
                resource("native_forward_d32_depth", d, trace, 0),
                resource("world_normal_valid", f, trace, 1),
                resource("owned_material_roughness_reflectivity_valid", f, trace, 2),
                resource("owned_unreflected_linear_rgb_alpha", f, trace, 3),
                field("projection_near_far_tan_xy", "FLOAT4", trace, 0),
                field(
                    "trace_distance_thickness_strength_reserved",
                    "FLOAT4",
                    trace,
                    16,
                ),
                field("extent_coarse_refinement", "UINT4", trace, 32),
            ];
            for (name, format, slot) in [
                ("fresh_reflection_rgb_confidence", f, 0),
                ("current_hit_texel_metric_z_valid", f, 1),
                ("current_depth", d, 2),
                ("current_normal", f, 3),
                ("current_material", f, 4),
                ("motion_status_if_admitted", f, 5),
                ("previous_resolved_reflection_if_admitted", f, 6),
                ("previous_hit_if_admitted", f, 7),
                ("previous_depth_if_admitted", d, 8),
                ("previous_normal_if_admitted", f, 9),
                ("previous_material_if_admitted", f, 10),
            ] {
                inputs.push(resource(name, format, resolve, slot));
            }
            for (name, format, offset) in [
                ("projection_near_far_tan_xy", "FLOAT4", 0),
                ("current_origin_weight", "FLOAT4", 16),
                ("previous_origin_reserved", "FLOAT4", 32),
                ("extent_history_reserved", "UINT4", 48),
            ] {
                inputs.push(field(name, format, resolve, offset));
            }
            for (name, slot) in [
                ("owned_unreflected_base", 0),
                ("owned_material", 1),
                ("resolved_reflection", 2),
            ] {
                inputs.push(resource(name, f, composite, slot));
            }
            (
                "gge.reference.ssr-owned-lab",
                inputs,
                vec![
                    uav("fresh_reflection_rgb_confidence", trace, 0),
                    uav("current_hit_texel_metric_z_valid", trace, 1),
                    uav("resolved_reflection_rgb_current_confidence", resolve, 0),
                    uav("history_weight_receiver_pixel_reason", resolve, 1),
                    uav("owned_reflection_mix_alpha_preserved", composite, 0),
                ],
                vec![
                    "owned_static_geometry_forward_perspective_fixed_axes",
                    "native_d32_depth_world_normal_exact_material_and_base",
                    "8x8_compute_groups_at_most_262144_lab_pixels",
                    "bounded_metric_16_32_64_steps_5_refinement",
                    "first_front_back_crossing_only_screen_visible_valid_hit",
                    "no_offscreen_or_invented_environment",
                    "edge_roughness_confidence_current_hit_required",
                    "compute_b0_trace_48_temporal_64_bytes",
                    "dual_receiver_hit_reprojection_depth_normal_material",
                    "same_surface_neighborhood_clamp_no_prior_on_invalid",
                    "exact_distinct_native_views",
                    "master_off_or_zero_strength_original_no_dispatch",
                    "no_game_inputs_or_real_performance_claim",
                ],
                "compute_no_viewport",
                "forward_metric_reflection_depth_hit_and_receiver_rejection",
                0,
                0,
            )
        }
        Layout::AoSpatialOwnedLab => {
            let program = "ao_spatial_cs";
            let f = "R32G32B32A32_FLOAT";
            let resource = |name, slot| {
                port(
                    name,
                    f,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            (
                "gge.reference.owned-ao-spatial-denoise",
                vec![
                    resource("actual_current_resolved_ao", 0),
                    resource("same_current_resolve_metric_position_valid", 1),
                    resource("same_current_resolve_world_normal_valid", 2),
                ],
                vec![port(
                    "current_spatial_visibility_center_metadata",
                    f,
                    Binding::ProgramUav {
                        program: program.into(),
                        slot: 0,
                    },
                )],
                vec![
                    "bounded_3x3_symmetric_normalized_metric_spatial_filter",
                    "strict_depth_plane_distance_normal_support_rejection",
                    "preserve_exact_neutral_and_unsupported_center_no_sky_or_history",
                    "current_center_support_validity_and_reserved_raw_preservation",
                    "presentation_only_private_factor_not_temporal_history",
                    "no_optional_cb_sampler_or_new_lighting_decomposition",
                    "8x8_compute_groups_at_most_262144_lab_pixels",
                    "old_ao_bundle_and_unfiltered_path_unchanged",
                    "no_game_inputs_or_real_performance_claim",
                ],
                "compute_no_viewport",
                "actual_current_metric_position_normal",
                0,
                0,
            )
        }
        Layout::AoRuntimeLab | Layout::AoOwnedLab => {
            let march = "ao_reconstruct_cs";
            let resolve = "ao_temporal_cs";
            let composite = "ao_ambient_composite_cs";
            let resource = |name, format, program: &str, slot| {
                port(
                    name,
                    format,
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            let field = |name, format, program: &str, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        slot: 0,
                        program: program.into(),
                        offset_bytes,
                    },
                )
            };
            let uav = |name, program: &str, slot| {
                port(
                    name,
                    "R32G32B32A32_FLOAT",
                    Binding::ProgramUav {
                        program: program.into(),
                        slot,
                    },
                )
            };
            let mut inputs = vec![
                resource("regular_d32_less_depth_r32_view", "R32_FLOAT", march, 0),
                resource("world_normal_and_valid", "R32G32B32A32_FLOAT", march, 1),
                field("near_far_tan_half_fov_xy", "FLOAT4", march, 0),
                field(
                    "radius_m_angular_bias_strength_reserved",
                    "FLOAT4",
                    march,
                    16,
                ),
                field("extent_directions_rings", "UINT4", march, 32),
            ];
            for (name, format, slot) in [
                ("fresh_ao_visibility_support_valid", "R32G32B32A32_FLOAT", 0),
                (
                    "current_metric_view_position_valid",
                    "R32G32B32A32_FLOAT",
                    1,
                ),
                ("current_world_normal_valid", "R32G32B32A32_FLOAT", 2),
                (
                    "qualified_previous_minus_current_uv_status_if_admitted",
                    "R32G32B32A32_FLOAT",
                    3,
                ),
                ("previous_resolved_ao_if_admitted", "R32G32B32A32_FLOAT", 4),
                ("previous_native_depth_if_admitted", "R32_FLOAT", 5),
                ("previous_world_normal_if_admitted", "R32G32B32A32_FLOAT", 6),
            ] {
                inputs.push(resource(name, format, resolve, slot));
            }
            for (name, format, offset) in [
                ("previous_near_far_tan_half_fov_xy", "FLOAT4", 0),
                ("current_world_origin_history_weight", "FLOAT4", 16),
                ("previous_world_origin_reserved", "FLOAT4", 32),
                ("extent_history_admission_reserved", "UINT4", 48),
            ] {
                inputs.push(field(name, format, resolve, offset));
            }
            for (name, slot) in [
                ("original_owned_linear_rec709", 0),
                ("exact_owned_diffuse_ambient_contribution_reserved_alpha", 1),
                ("resolved_ao_visibility_support_valid", 2),
            ] {
                inputs.push(resource(name, "R32G32B32A32_FLOAT", composite, slot));
            }
            let outputs = vec![
                uav("fresh_ao_visibility_support_valid", march, 0),
                uav("metric_view_position_valid", march, 1),
                uav("resolved_ao_visibility_support_valid", resolve, 0),
                uav("history_weight_prior_pixel_reason_diagnostic", resolve, 1),
                uav("ambient_only_composite_original_alpha", composite, 0),
            ];
            (
                "gge.reference.ao-owned-lab",
                inputs,
                outputs,
                vec![
                    "owned_static_world_geometry_forward_perspective_fixed_axes",
                    "native_d32_less_depth_and_world_normal_valid",
                    "strict_distinct_equal_extent_single_mip_views",
                    "8x8_compute_groups_at_most_262144_lab_pixels",
                    "metric_radius_fixed_denominator_8_16_32_taps",
                    "far_discontinuity_and_invalid_sky_neutral_fallback",
                    "compute_b0_march_48_temporal_64_bytes",
                    "qualified_motion_prior_metric_depth_normals_and_same_surface_clamp",
                    "no_optional_history_binding_on_cut_missing_or_invalid_motion",
                    "exact_owned_diffuse_ambient_only_preserve_other_light_alpha",
                    "master_off_or_zero_strength_original_no_dispatch",
                    "no_game_inputs_or_real_performance_claim",
                ],
                "compute_no_viewport",
                "forward_d32_metric_reconstruction_silhouette_reject",
                0,
                0,
            )
        }
        Layout::CloudSelfShadowOwnedLab => {
            let baseline = "cloud_temporal_march_cs";
            let march = "cloud_self_shadow_cs";
            let resource = |name, program: &str, slot| {
                port(
                    name,
                    "R32G32B32A32_FLOAT",
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            let field = |name, format, program: &str, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        slot: 0,
                        program: program.into(),
                        offset_bytes,
                    },
                )
            };
            let uav = |name, program: &str, slot| {
                port(
                    name,
                    "R32G32B32A32_FLOAT",
                    Binding::ProgramUav {
                        program: program.into(),
                        slot,
                    },
                )
            };
            let mut inputs = vec![
                resource("owned_scene_linear_rec709", baseline, 0),
                resource("unit_world_ray_and_opaque_distance_m", baseline, 1),
                resource("owned_scene_linear_rec709", march, 0),
                resource("unit_world_ray_and_opaque_distance_m", march, 1),
                resource("actual_current_old_march_composite", march, 2),
                resource("actual_current_old_march_scatter_transmittance", march, 3),
                resource("actual_current_old_march_geometry", march, 4),
            ];
            for (name, format, offset) in [
                ("origin_time", "FLOAT4", 0),
                ("box_min_extinction_per_meter", "FLOAT4", 16),
                ("box_max_variation", "FLOAT4", 32),
                ("wind_scale", "FLOAT4", 48),
                ("sun_direction_g", "FLOAT4", 64),
                ("sun_radiance", "FLOAT4", 80),
                ("ambient", "FLOAT4", 96),
                ("extent_steps_seed", "UINT4", 112),
                (
                    "coverage_extinction_gain_feather_vertical_taper",
                    "FLOAT4",
                    128,
                ),
            ] {
                inputs.push(field(name, format, baseline, offset));
                inputs.push(field(name, format, march, offset));
            }
            inputs.push(field("light_steps_reserved_zero", "UINT4", march, 144));
            let outputs = vec![
                uav("actual_current_old_march_composite", baseline, 0),
                uav(
                    "actual_current_old_march_scatter_transmittance",
                    baseline,
                    1,
                ),
                uav("actual_current_old_march_geometry", baseline, 2),
                uav(
                    "self_shadow_cloud_composite_linear_rec709_current_alpha",
                    march,
                    0,
                ),
                uav(
                    "current_self_shadow_premultiplied_scatter_and_transmittance",
                    march,
                    1,
                ),
                uav(
                    "actual_second_pass_primary_secondary_midpoints_direct_loss_independent_opacity",
                    march,
                    2,
                ),
            ];
            (
                "gge.reference.cloud-self-shadow-owned-lab",
                inputs,
                outputs,
                vec![
                    "explicit_current_owned_camera_weather_metric_ray_scene_linear_pair",
                    "strictly_distinct_native_current_single_mip_equal_extent_views",
                    "paired_private_old_144_new_160_b0_8x8_at_most_262144_lab_pixels",
                    "actual_exact_unchanged_native_old_march_current_baseline_three_internal_outputs",
                    "two_or_four_forward_sun_box_midpoint_samples_per_positive_primary_optical",
                    "bounded_direct_loss_separate_ambient_and_actual_raw_old_transmittance_alpha_preserved",
                    "actual_raw_old_composite_scatter_on_no_loss_malformed_or_miss",
                    "independent_active_opacity_not_one_minus_old_transmittance",
                    "actual_second_pass_primary_secondary_counts_max_384_total_density_evaluations_not_timing",
                    "off_or_empty_returns_original_without_dispatch_no_history",
                    "no_scene_occluder_game_inputs_or_measured_fps",
                ],
                "compute_no_viewport",
                "actual_current_metric_ray_direct_sun_attenuation_only",
                0,
                0,
            )
        }
        Layout::CloudMultipleScatterOwnedLab => {
            let program = "cloud_multiple_scatter_cs";
            let mut inputs: Vec<_> = [
                "owned_scene_linear_rec709",
                "actual_current_unit_world_ray_and_opaque_distance_m",
                "actual_current_unshadowed_composite",
                "actual_current_unshadowed_scatter_transmittance",
                "actual_current_old_march_geometry",
                "actual_current_native_single_shadow_composite",
                "actual_current_native_single_shadow_scatter_transmittance",
                "actual_current_native_primary_secondary_counts_loss_independent_opacity",
            ]
            .into_iter()
            .enumerate()
            .map(|(slot, name)| {
                port(
                    name,
                    "R32G32B32A32_FLOAT",
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot: slot as u8,
                    },
                )
            })
            .collect();
            for (name, format, offset_bytes) in [
                ("same_current_origin_time", "FLOAT4", 0),
                ("same_current_box_min_extinction_per_meter", "FLOAT4", 16),
                ("same_current_box_max_variation", "FLOAT4", 32),
                ("same_current_wind_scale", "FLOAT4", 48),
                ("same_current_sun_direction_g", "FLOAT4", 64),
                ("same_current_sun_incident_radiance", "FLOAT4", 80),
                ("same_current_ambient", "FLOAT4", 96),
                ("same_current_extent_steps_seed", "UINT4", 112),
                (
                    "same_current_coverage_extinction_gain_feather_vertical_taper",
                    "FLOAT4",
                    128,
                ),
                ("same_current_light_steps_reserved", "UINT4", 144),
                ("explicit_redistribution_fraction_reserved", "FLOAT4", 160),
            ] {
                inputs.push(port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        slot: 0,
                        program: program.into(),
                        offset_bytes,
                    },
                ));
            }
            let outputs = vec![
                port(
                    "current_bounded_redistribution_composite_raw_alpha",
                    "R32G32B32A32_FLOAT",
                    Binding::ProgramUav {
                        program: program.into(),
                        slot: 0,
                    },
                ),
                port(
                    "current_bounded_redistribution_scatter_raw_transmittance",
                    "R32G32B32A32_FLOAT",
                    Binding::ProgramUav {
                        program: program.into(),
                        slot: 1,
                    },
                ),
            ];
            (
                "gge.reference.cloud-multiple-scatter-owned-lab",
                inputs,
                outputs,
                vec![
                    "actual_exact_current_native_old_march_and_single_shadow_writers",
                    "sealed_same_current_source_metric_rays_private_144_160_176_prefix",
                    "actual_counts_and_dimensionless_direct_loss_independent_opacity_never_one_minus_T",
                    "explicit_nonnegative_bounded_isotropic_redistribution_fraction_half_max",
                    "per_channel_actual_native_unshadowed_headroom_and_positive_rounded_scatter_delta",
                    "raw_single_shadow_no_contribution_invalid_or_miss_preserves_T_alpha",
                    "no_additional_density_evaluations_or_history_third_current_arithmetic_dispatch_only",
                    "zero_fraction_literal_old_shadow_OFF_original_no_old_markers_no_game_or_timing",
                ],
                "compute_no_viewport",
                "current_bounded_isotropic_cloud_redistribution_proxy",
                0,
                0,
            )
        }
        Layout::CloudTemporalLab => {
            let march = "cloud_temporal_march_cs";
            let resolve = "cloud_temporal_resolve_cs";
            let resource = |name, program: &str, slot| {
                port(
                    name,
                    "R32G32B32A32_FLOAT",
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            let field = |name, format, program: &str, offset_bytes| {
                port(
                    name,
                    format,
                    Binding::ProgramConstantField {
                        stage: "compute".into(),
                        slot: 0,
                        program: program.into(),
                        offset_bytes,
                    },
                )
            };
            let uav = |name, program: &str, slot| {
                port(
                    name,
                    "R32G32B32A32_FLOAT",
                    Binding::ProgramUav {
                        program: program.into(),
                        slot,
                    },
                )
            };
            let mut inputs = vec![
                resource("owned_scene_linear_rec709", march, 0),
                resource("unit_world_ray_and_opaque_distance_m", march, 1),
            ];
            for (name, format, offset) in [
                ("origin_time", "FLOAT4", 0),
                ("box_min_extinction_per_meter", "FLOAT4", 16),
                ("box_max_variation", "FLOAT4", 32),
                ("wind_scale", "FLOAT4", 48),
                ("sun_direction_g", "FLOAT4", 64),
                ("sun_radiance", "FLOAT4", 80),
                ("ambient", "FLOAT4", 96),
                ("extent_steps_seed", "UINT4", 112),
                (
                    "coverage_extinction_gain_feather_vertical_taper",
                    "FLOAT4",
                    128,
                ),
            ] {
                inputs.push(field(name, format, march, offset));
            }
            for (name, slot) in [
                ("owned_scene_linear_rec709", 0),
                ("current_unit_world_ray_and_opaque_distance_m", 1),
                ("current_premultiplied_scatter_and_transmittance", 2),
                ("current_optical_centroid_entry_exit_opaque_m", 3),
                ("previous_resolved_scatter_and_transmittance_if_admitted", 4),
                (
                    "previous_optical_centroid_entry_exit_opaque_m_if_admitted",
                    5,
                ),
            ] {
                inputs.push(resource(name, resolve, slot));
            }
            for (name, format, offset) in [
                ("current_world_camera_origin", "FLOAT4", 0),
                ("previous_origin_tan_half_fov_x", "FLOAT4", 16),
                ("previous_right_tan_half_fov_y", "FLOAT4", 32),
                ("previous_up_history_weight", "FLOAT4", 48),
                ("previous_forward", "FLOAT4", 64),
                ("world_wind_back_advection_m", "FLOAT4", 80),
                ("extent_history_admission", "UINT4", 96),
            ] {
                inputs.push(field(name, format, resolve, offset));
            }
            let outputs = vec![
                uav("fresh_cloud_composite_linear_rec709", march, 0),
                uav("current_premultiplied_scatter_and_transmittance", march, 1),
                uav("current_optical_centroid_entry_exit_opaque_m", march, 2),
                uav("resolved_cloud_composite_current_alpha", resolve, 0),
                uav(
                    "resolved_cloud_scatter_and_transmittance_history",
                    resolve,
                    1,
                ),
                uav("history_weight_prior_pixel_reason_diagnostic", resolve, 2),
            ];
            (
                "gge.reference.cloud-temporal-lab",
                inputs,
                outputs,
                vec![
                    "owned_synthetic_same_frame_camera_rays_and_scene_linear_color",
                    "finite_metric_opaque_sky_distance_not_device_depth",
                    "strictly_distinct_single_mip_equal_extent_views",
                    "compute_b0_march_144_resolve_112_bytes",
                    "8x8_compute_group_at_most_262144_lab_pixels",
                    "at_most_64_midpoint_samples_per_ray",
                    "optical_depth_weighted_world_centroid",
                    "previous_history_only_on_valid_consecutive_sky",
                    "world_wind_back_advection_nearest_history_and_current_neighbourhood_clamp",
                    "off_or_empty_returns_original_without_dispatch",
                    "no_game_inputs_or_publisher_authentication",
                ],
                "compute_no_viewport",
                "opaque_ray_distance_clip_and_sky_only_temporal",
                0,
                0,
            )
        }
        Layout::CloudReducedOwnedLab => {
            let march = "cloud_reduced_march_cs";
            let compose = "cloud_reduced_compose_cs";
            let resource = |name, program: &str, slot| {
                port(
                    name,
                    "R32G32B32A32_FLOAT",
                    Binding::ProgramResource {
                        stage: "compute".into(),
                        program: program.into(),
                        slot,
                    },
                )
            };
            let uav = |name, program: &str, slot| {
                port(
                    name,
                    "R32G32B32A32_FLOAT",
                    Binding::ProgramUav {
                        program: program.into(),
                        slot,
                    },
                )
            };
            let mut inputs = vec![
                resource(
                    "current_full_unit_world_ray_and_opaque_distance_m",
                    march,
                    0,
                ),
                resource("current_full_scene_linear_rec709", compose, 0),
                resource(
                    "current_full_unit_world_ray_and_opaque_distance_m",
                    compose,
                    1,
                ),
                resource("current_exact_half_area_tau_entry_exit_steps", compose, 2),
            ];
            for program in [march, compose] {
                for (name, format, offset_bytes) in [
                    ("origin_time", "FLOAT4", 0),
                    ("box_min_extinction_per_meter", "FLOAT4", 16),
                    ("box_max_variation", "FLOAT4", 32),
                    ("wind_scale", "FLOAT4", 48),
                    ("sun_direction_g", "FLOAT4", 64),
                    ("sun_radiance", "FLOAT4", 80),
                    ("ambient", "FLOAT4", 96),
                    ("full_extent_steps_seed", "UINT4", 112),
                    (
                        "coverage_extinction_gain_feather_vertical_taper",
                        "FLOAT4",
                        128,
                    ),
                    ("camera_right_tan_half_fov_x", "FLOAT4", 144),
                    ("camera_up_tan_half_fov_y", "FLOAT4", 160),
                    ("camera_forward_reserved_zero", "FLOAT4", 176),
                ] {
                    inputs.push(port(
                        name,
                        format,
                        Binding::ProgramConstantField {
                            stage: "compute".into(),
                            slot: 0,
                            program: program.into(),
                            offset_bytes,
                        },
                    ));
                }
            }
            let outputs = vec![
                uav(
                    "current_half_area_tau_entry_exit_actual_midpoints",
                    march,
                    0,
                ),
                uav("current_full_linear_composite_original_alpha", compose, 0),
                uav(
                    "current_full_tau_transmittance_mode_actual_fallback_midpoints",
                    compose,
                    1,
                ),
            ];
            (
                "gge.reference.cloud-reduced-owned-lab",
                inputs,
                outputs,
                vec![
                    "same_current_private_192_byte_b0_and_full_metric_ray_producer",
                    "ceil_half_each_axis_complete_2x2_exact_sky_camera_ray_admission",
                    "positive_metric_segments_endpoint_world_separation_quarter_lattice_cell",
                    "four_coherent_positive_bounded_spread_tau_taps_or_fresh_full_midpoint_fallback",
                    "full_actual_ray_phase_source_alpha_and_original_no_hit",
                    "current_only_scratch_no_temporal_history_no_old_markers",
                    "actual_density_midpoint_counts_not_gpu_timing_or_game_authority",
                ],
                "compute_no_viewport",
                "current_metric_sky_coherence_full_fallback",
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
                Layout::CloudReference
                    | Layout::CloudWeatherReference
                    | Layout::CloudTemporalLab
                    | Layout::CloudReducedOwnedLab
                    | Layout::AoOwnedLab
                    | Layout::AoSpatialOwnedLab
                    | Layout::DepthHierarchyOwnedLab
                    | Layout::AoReducedOwnedLab
                    | Layout::SsrOwnedLab
                    | Layout::SsrSpatialOwnedLab
                    | Layout::SsrFresnelOwnedLab
                    | Layout::SsrEnvironmentOwnedLab
                    | Layout::SsrHierarchyOwnedLab
                    | Layout::DiffuseOwnedLab
                    | Layout::DiffuseHierarchyOwnedLab
                    | Layout::DiffuseSpatialOwnedLab
                    | Layout::HemisphereAmbientOwnedLab
                    | Layout::HorizonAoOwnedLab
                    | Layout::ContactOwnedLab
                    | Layout::ContactDiskOwnedLab
                    | Layout::ContactReliefOwnedLab
                    | Layout::WeatherLightLab
                    | Layout::WeatherAtmosphereOwnedLab
                    | Layout::WeatherSolarDiskOwnedLab
                    | Layout::FogOwnedLab
                    | Layout::FogReducedOwnedLab
                    | Layout::FogLocalOwnedLab
                    | Layout::FogDensityOwnedLab
                    | Layout::WaterOwnedLab
                    | Layout::WaterDetailFoamOwnedLab
                    | Layout::WaterMediumOwnedLab
                    | Layout::MaterialOwnedLab
                    | Layout::MaterialClearCoatOwnedLab
                    | Layout::SkinDiffusionOwnedLab
                    | Layout::MaterialSpotlightOwnedLab
                    | Layout::CloudShadowLab
                    | Layout::CloudSelfShadowOwnedLab
                    | Layout::CloudMultipleScatterOwnedLab
                    | Layout::ColorGradeOwnedLab
                    | Layout::ColorLutOwnedLab
                    | Layout::SpatialAaOwnedLab
                    | Layout::SharpenOwnedLab
                    | Layout::DofOwnedLab
                    | Layout::LensOpticsOwnedLab
                    | Layout::BloomOwnedLab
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
            Layout::AoReducedOwnedLab => vec![
                "gge.d3d11.depth-hierarchy-owned-lab.v1".into(),
                "gge.d3d11.ao-owned-lab.v1".into(),
            ],
            Layout::PreviewSdr
            | Layout::AutoExposure
            | Layout::LinearG01OwnedLab
            | Layout::LdrGainOwnedLab => {
                vec!["gge.d3d11.copy.v1:fullscreen_vs".into()]
            }
            _ => vec![],
        },
        color_transform: matches!(
            layout,
            Layout::PreviewSdr | Layout::AutoExposure | Layout::LinearG01OwnedLab
        )
        .then(|| {
            let split = matches!(layout, Layout::LinearG01OwnedLab);
            ColorTransform {
                input_domain: "scene_linear_rec709_nonnegative".into(),
                output_domain: if split {
                    "sdr_srgb_encoded_in_unorm_paired_r32_uint_validity"
                } else {
                    "sdr_srgb_encoded_in_unorm"
                }
                .into(),
                knee: 0.25,
                white_point: 4.0,
                shoulder_power: 5,
                transfer: if split {
                    "iec_srgb_once_final_only"
                } else {
                    "iec_srgb_once"
                }
                .into(),
                alpha: if split {
                    "raw_tone_linear_then_final_straight_alpha_nearest_even_unorm8"
                } else {
                    "straight_linear_passthrough_quantized_unorm8"
                }
                .into(),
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
        } else if matches!(layout, Layout::LdrGainOwnedLab) {
            vec![Tunable {
                name: "linear_gain".into(),
                default: 1.0,
                min: 0.5,
                max: 2.0,
                unit: "display_linear_gain".into(),
            }]
        } else if matches!(layout, Layout::ColorGradeOwnedLab) {
            [
                ("white_balance_gain_r", 1., 0.5, 2., "linear_gain"),
                ("white_balance_gain_g", 1., 0.5, 2., "linear_gain"),
                ("white_balance_gain_b", 1., 0.5, 2., "linear_gain"),
                ("saturation", 1., 0., 2., "relative_chroma"),
                ("contrast", 1., 0.5, 1.5, "relative_midpoint_slope"),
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
        } else if matches!(layout, Layout::SpatialAaOwnedLab) {
            [
                (
                    "contrast_threshold",
                    0.125,
                    1. / 256.,
                    0.5,
                    "display_linear_rec709_relative",
                ),
                ("strength", 0., 0., 0.5, "relative_convex_edge_blend"),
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
        } else if matches!(layout, Layout::SharpenOwnedLab) {
            [
                (
                    "contrast_threshold",
                    0.125,
                    1. / 256.,
                    0.5,
                    "display_linear_rec709_relative",
                ),
                (
                    "strength",
                    0.,
                    0.,
                    0.5,
                    "relative_bounded_luminance_highpass",
                ),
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
        } else if matches!(layout, Layout::BloomOwnedLab) {
            [
                ("threshold", 1., 0.25, 16., "relative_hdr_luminance"),
                (
                    "knee",
                    0.5,
                    0.,
                    16.,
                    "hdr_luminance_zero_or_at_least_1_over_256_at_most_threshold",
                ),
                ("strength", 0., 0., 0.5, "relative_bloom_addition"),
                ("half_radius", 2., 1., 3., "integer_half_pixels"),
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
        quality: if matches!(layout, Layout::AoReducedOwnedLab) {
            Quality {
                applicability: "owned_lab_half_resolution_coherent_metric_kernel".into(),
                levels: vec!["performance_8".into(), "balanced_16".into()],
            }
        } else if matches!(layout, Layout::CloudSelfShadowOwnedLab) {
            Quality {
                applicability:
                    "owned_lab_primary_16_32_64_secondary_2_or_4_midpoint_density_samples".into(),
                levels: vec!["secondary_2".into(), "secondary_4".into()],
            }
        } else if matches!(layout, Layout::CloudShadowLab) {
            Quality {
                applicability: "owned_lab_exact_cloud_density_bounded_sun_ray_midpoint_steps"
                    .into(),
                levels: vec!["low_16".into(), "balanced_32".into(), "high_64".into()],
            }
        } else if matches!(layout, Layout::WaterOwnedLab) {
            Quality {
                applicability: "owned_lab_two_bounded_visible_rays_five_refinement_each".into(),
                levels: vec!["low_16".into(), "balanced_32".into(), "high_64".into()],
            }
        } else if matches!(layout, Layout::FogLocalOwnedLab) {
            Quality {
                applicability: "owned_lab_global_16_32_64_local_fixed_16_plus_front_split".into(),
                levels: vec!["low_16".into(), "balanced_32".into(), "high_64".into()],
            }
        } else if matches!(layout, Layout::FogDensityOwnedLab) {
            Quality {
                applicability:
                    "owned_lab_global_16_32_64_local_three_positive_nodes_per_visible_layer".into(),
                levels: vec!["low_16".into(), "balanced_32".into(), "high_64".into()],
            }
        } else if matches!(layout, Layout::FogOwnedLab | Layout::FogReducedOwnedLab) {
            Quality {
                applicability: "owned_lab_bounded_midpoint_steps_optional_front_split".into(),
                levels: vec!["low_16".into(), "balanced_32".into(), "high_64".into()],
            }
        } else if matches!(layout, Layout::AoOwnedLab) {
            Quality {
                applicability: "owned_lab_bounded_metric_kernel_taps".into(),
                levels: vec!["low_8".into(), "balanced_16".into(), "high_32".into()],
            }
        } else if matches!(layout, Layout::ContactOwnedLab) {
            Quality {
                applicability: "owned_lab_bounded_contact_coarse_steps_four_refinement".into(),
                levels: vec!["low_16".into(), "balanced_32".into(), "high_64".into()],
            }
        } else if matches!(
            layout,
            Layout::DiffuseOwnedLab | Layout::DiffuseHierarchyOwnedLab
        ) {
            Quality {
                applicability: "owned_lab_bounded_diffuse_taps_plus_three_visibility_probes".into(),
                levels: vec!["low_8".into(), "balanced_16".into(), "high_32".into()],
            }
        } else if matches!(layout, Layout::SsrOwnedLab | Layout::SsrHierarchyOwnedLab) {
            Quality {
                applicability: "owned_lab_bounded_coarse_steps_plus_five_refinement".into(),
                levels: vec!["low_16".into(), "balanced_32".into(), "high_64".into()],
            }
        } else if matches!(
            layout,
            Layout::CloudTemporalLab | Layout::CloudReducedOwnedLab
        ) {
            Quality {
                applicability: "owned_lab_fixed_midpoint_step_count".into(),
                levels: vec!["low_16".into(), "balanced_32".into(), "high_64".into()],
            }
        } else {
            Quality {
                applicability: "not_applicable_reference_fixture".into(),
                levels: vec![],
            }
        },
    }
}
