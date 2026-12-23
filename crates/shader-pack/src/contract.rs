//! Schema 2 metadata. There are exactly two reviewed first-party fixture contracts.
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
            topology: "triangle_list".into(),
            samples: 1,
            viewport: viewport.into(),
            culling: "none".into(),
            blending: "off".into(),
            depth: depth.into(),
            vertex_stride_bytes: stride,
            vs_b0_bytes: b0,
        },
        dependencies: vec![],
        tunable_params: vec![],
        quality: Quality {
            applicability: "not_applicable_reference_fixture".into(),
            levels: vec![],
        },
    }
}
