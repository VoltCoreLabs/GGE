//! Print a CPU-side plan for explicitly declared own-host views. Never makes a GPU call.
use gge_core::frame_graph::*;
fn main() {
    let args: Vec<_> = std::env::args().skip(1).take(2).collect();
    let post = match args.as_slice() {
        [s] if s == "--post" => true,
        [s] if s == "--off" => false,
        _ => {
            eprintln!("Usage: plan_owned_preview --off | --post");
            std::process::exit(2);
        }
    };
    let hdr = Shape {
        width: 64,
        height: 48,
        samples: 1,
        format: Format::Rgba32Float,
        domain: Domain::SceneLinearRec709,
    };
    let sdr = Shape {
        format: Format::Rgba8Unorm,
        domain: Domain::DisplayEncodedSrgb,
        ..hdr
    };
    let src = ResourceId(1);
    let dst = ResourceId(2);
    let resources = [
        Resource {
            id: src,
            shape: hdr,
            storage: Storage::Input { backing: 101 },
        },
        Resource {
            id: dst,
            shape: sdr,
            storage: Storage::ExternalOutput { backing: 102 },
        },
    ];
    let on = Variant::new(1).unwrap();
    let off = Variant::new(0).unwrap();
    let reads = [Port {
        id: src,
        expected: hdr,
    }];
    let writes = [Port {
        id: dst,
        expected: sdr,
    }];
    let preview = Pass {
        id: PassId(8),
        name: "owned scene-linear to display preview",
        reads: &reads,
        writes: &writes,
        after: &[],
        variants: Variants::only(on),
    };
    let chosen = if post { dst } else { src }; // Off exports the unchanged scene view, not encoded SDR.
    let plan = compile(
        &resources,
        &[preview],
        &[chosen],
        if post { on } else { off },
    )
    .expect("checked fixture plan");
    println!(
        "CPU plan only; zero GPU operations. export={} passes={} logical_transient_slots={}",
        chosen.0,
        plan.order.len(),
        plan.transient_slot_count
    );
    for pass in plan.order {
        println!("pass {}", pass.0);
    }
    for l in plan.lifetimes {
        println!(
            "resource {} indices {}..={} hint {:?}",
            l.resource.0, l.first, l.last, l.transient_slot
        );
    }
}
