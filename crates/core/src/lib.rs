//! Pure, side-effect-free GGE policy and logical render planning. No process access, GPU bindings, or game detection.
#![forbid(unsafe_code)]

pub mod compatibility;
pub mod frame_graph;

pub mod transient_plan;
