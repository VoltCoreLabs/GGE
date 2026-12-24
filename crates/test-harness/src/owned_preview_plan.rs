//! Specialize the logical graph to the only native pass implemented by this fixture.
use gge_core::frame_graph::{self as fg, *};

const HDR: ResourceId = ResourceId(1);
const SDR: ResourceId = ResourceId(2);
const POST: PassId = PassId(8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Execution {
    Original,
    NeutralSdr,
}

pub(crate) struct Plan {
    compiled: Compiled,
    export: ResourceId,
}
impl Plan {
    pub(crate) fn new(extent: (u32, u32), enabled: bool) -> Result<Self, PlanError> {
        let hdr = Shape {
            width: extent.0,
            height: extent.1,
            samples: 1,
            format: Format::Rgba32Float,
            domain: Domain::SceneLinearRec709,
        };
        let sdr = Shape {
            format: Format::Rgba8Unorm,
            domain: Domain::DisplayEncodedSrgb,
            ..hdr
        };
        // These are logical backing keys; the native adapter separately proves the exact owned
        // COM resources for both keys. The output is not initialized by importing its storage.
        let resources = [
            Resource {
                id: HDR,
                shape: hdr,
                storage: Storage::Input { backing: 1 },
            },
            Resource {
                id: SDR,
                shape: sdr,
                storage: Storage::ExternalOutput { backing: 2 },
            },
        ];
        let on = Variant::new(1).unwrap();
        let off = Variant::new(0).unwrap();
        let reads = [Port {
            id: HDR,
            expected: hdr,
        }];
        let writes = [Port {
            id: SDR,
            expected: sdr,
        }];
        let passes = [Pass {
            id: POST,
            name: "owned neutral SDR",
            reads: &reads,
            writes: &writes,
            after: &[],
            variants: Variants::only(on),
        }];
        let export = if enabled { SDR } else { HDR };
        let compiled = fg::compile(
            &resources,
            &passes,
            &[export],
            if enabled { on } else { off },
        )?;
        Ok(Self { compiled, export })
    }

    /// The adapter has two native dispatches and no physical transient slots. Refuse any
    /// schedule/exports/lifetimes it cannot execute, rather than silently ignoring them.
    pub(crate) fn execution(&self) -> Result<Execution, &'static str> {
        let c = &self.compiled;
        if c.transient_slot_count != 0 {
            return Err("unsupported preview transient slots");
        }
        let (execution, wanted) = match (self.export, c.order.as_slice()) {
            (HDR, []) => (
                Execution::Original,
                &[Lifetime {
                    resource: HDR,
                    first: 0,
                    last: 0,
                    transient_slot: None,
                }][..],
            ),
            (SDR, [POST]) => (
                Execution::NeutralSdr,
                &[
                    Lifetime {
                        resource: HDR,
                        first: 0,
                        last: 0,
                        transient_slot: None,
                    },
                    Lifetime {
                        resource: SDR,
                        first: 0,
                        last: 1,
                        transient_slot: None,
                    },
                ][..],
            ),
            _ => return Err("unsupported preview pass order/export"),
        };
        if c.lifetimes != wanted {
            return Err("unsupported preview resource lifetimes");
        }
        Ok(execution)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_two_executable_variants_and_no_transient_slots() {
        for extent in [(1, 1), (64, 64), (37, 19)] {
            assert_eq!(
                Plan::new(extent, false).unwrap().execution(),
                Ok(Execution::Original)
            );
            let mut plan = Plan::new(extent, true).unwrap();
            assert_eq!(plan.execution(), Ok(Execution::NeutralSdr));
            plan.compiled.order.clear();
            assert!(plan.execution().is_err());
            let mut plan = Plan::new(extent, true).unwrap();
            plan.compiled.lifetimes[1].transient_slot = Some(0);
            assert!(plan.execution().is_err());
            let mut plan = Plan::new(extent, false).unwrap();
            plan.compiled.transient_slot_count = 1;
            assert!(plan.execution().is_err());
        }
        assert!(Plan::new((0, 64), false).is_err());
    }
}
