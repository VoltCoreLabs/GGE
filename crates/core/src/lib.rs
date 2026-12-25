//! Pure, side-effect-free GGE policy and logical render planning. No process access, GPU bindings, or game detection.
#![forbid(unsafe_code)]

pub mod adaptive_budget;
pub mod compatibility;
pub mod frame_graph;
pub mod overlay;

pub mod transient_plan;

pub mod execution_plan;
