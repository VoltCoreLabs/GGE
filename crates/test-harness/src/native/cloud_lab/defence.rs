//! Native hostile-wire fixture. It deliberately bypasses host admission only in this dedicated
//! synthetic test; proves shader-side rejection and exact binary32 cutoff on real DXBC/WARP.
use super::{Inputs, Lab, Resources, Tex, dispatch};
use crate::cloud_scene;
use gge_shader_pack::cloud::{
    MAX_DISTANCE,
    temporal::{self, Action, Quality},
};

pub(super) fn exercise(lab: &Lab<'_>, quality: Quality) -> Result<(), String> {
    let extent = [8, 3];
    let p = cloud_scene::frame(1, 1, 0, extent, quality, Some(0.));
    let c = cloud_scene::frame(2, 1, 0, extent, quality, Some(0.));
    let Action::Active(plan) = temporal::select(true, c, Some(p)).map_err(super::refused)? else {
        return Err("defence active plan".into());
    };
    let valid = plan.constants().map_err(super::refused)?;
    let mut input = Inputs::new(lab.device, c)?;
    input.rays = Some(Tex::new(lab.device, extent, true, false)?);
    // All pixels are explicit synthetic sky rays from this camera, no prior inference.
    let mut scene = cloud_scene::scene(c)?;
    for (r, v) in scene.rays.iter_mut().zip(&mut scene.ray_pixels) {
        r.opaque_distance = MAX_DISTANCE;
        v[3] = MAX_DISTANCE;
    }
    input.background.upload(lab.ctx, extent, &scene.source)?;
    input.rays()?.upload(lab.ctx, extent, &scene.ray_pixels)?;
    let r = Resources::new(lab.device, c, lab.pack)?;
    let foreign = Tex::new(lab.device, extent, true, true)?;
    let wrong = Tex {
        tex: r.fresh_scatter.tex.clone(),
        srv: foreign.srv.clone(),
        uav: r.fresh_scatter.uav.clone(),
    };
    if wrong.evidence().is_ok() {
        return Err("native mismatched SRV backing accepted".into());
    }
    let wrong = Tex {
        tex: r.fresh_scatter.tex.clone(),
        srv: r.fresh_scatter.srv.clone(),
        uav: foreign.uav.clone(),
    };
    if wrong.evidence().is_ok() {
        return Err("native mismatched UAV backing accepted".into());
    }
    r.view_roles(&input, 0, true)?;
    let boundary = 1_f32 - 0.0001_f32;
    let inside = f32::from_bits(boundary.to_bits() - 1);
    let mut now = [[0.001, 0.002, 0.003, inside]; 24];
    let mut prev = now;
    let geo = [[200., 150., 250., MAX_DISTANCE]; 24];
    let mut prev_geo = geo;
    let pixel = 11usize;
    let coord = [3., 1.];
    let run = |wire: &[u8; temporal::RESOLVE_BYTES],
               now: &[[f32; 4]],
               prev: &[[f32; 4]],
               old_geo: &[[f32; 4]],
               expected: [f32; 4],
               sentinel: bool|
     -> Result<(), String> {
        r.fresh_scatter.upload(lab.ctx, extent, now)?;
        r.resolved[1].upload(lab.ctx, extent, prev)?;
        r.geometry[0].upload(lab.ctx, extent, &geo)?;
        r.geometry[1].upload(lab.ctx, extent, old_geo)?;
        let clear = [17., 17., 17., 17.];
        // SAFETY: explicit malformed private b0 is intended negative input; all native views
        // remain real, typed, nonaliased. Sentinel is outside the actual render/profiling path.
        unsafe {
            lab.ctx
                .ClearUnorderedAccessViewFloat(r.diagnostic.uav.as_ref().unwrap(), &clear);
            lab.ctx
                .UpdateSubresource(&r.resolve_cb, 0, None, wire.as_ptr().cast(), 0, 0);
        }
        dispatch(
            lab.ctx,
            &r.resolve,
            &r.resolve_cb,
            [
                input.background.read_view()?,
                input.rays()?.read_view()?,
                r.fresh_scatter.read_view()?,
                r.geometry[0].read_view()?,
                r.resolved[1].read_view()?,
                r.geometry[1].read_view()?,
            ],
            [
                r.composite.write_view()?,
                r.resolved[0].write_view()?,
                r.diagnostic.write_view()?,
            ],
            extent,
        );
        let diagnostic = input.read(lab.ctx, &r.diagnostic.tex)?;
        if sentinel {
            if diagnostic.iter().any(|&v| v != clear) {
                return Err("dimension mismatch wrote diagnostic".into());
            }
            return Ok(());
        }
        if diagnostic[pixel] != expected {
            return Err(format!(
                "defence diagnostic {:?} vs {expected:?}",
                diagnostic[pixel]
            ));
        }
        let result = input.read(lab.ctx, &r.resolved[0].tex)?;
        if expected[0] == 0. && result[pixel] != now[pixel] {
            return Err("invalid history changed fresh scatter".into());
        }
        Ok(())
    };
    run(
        &valid,
        &now,
        &prev,
        &prev_geo,
        [temporal::HISTORY_WEIGHT, coord[0], coord[1], 4.],
        false,
    )?;
    now[pixel][3] = boundary;
    run(&valid, &now, &prev, &prev_geo, [0., -1., -1., 1.], false)?;
    now[pixel][3] = inside;
    prev[pixel][3] = boundary;
    run(&valid, &now, &prev, &prev_geo, [0., -1., -1., 3.], false)?;
    prev[pixel][3] = inside;
    prev_geo[pixel][3] = 300.;
    run(&valid, &now, &prev, &prev_geo, [0., -1., -1., 3.], false)?;
    prev_geo[pixel] = geo[pixel];
    prev_geo[pixel] = [400., 350., 450., MAX_DISTANCE];
    run(&valid, &now, &prev, &prev_geo, [0., -1., -1., 3.], false)?;
    prev_geo[pixel] = geo[pixel];
    prev[pixel][0] = f32::NAN;
    run(&valid, &now, &prev, &prev_geo, [0., -1., -1., 3.], false)?;
    prev[pixel] = now[pixel];
    // For optical mismatch keep both samples nonempty (avoid rejecting only on empty).
    now[pixel][3] = 0.5;
    prev[pixel][3] = 0.8;
    run(&valid, &now, &prev, &prev_geo, [0., -1., -1., 3.], false)?;
    now[pixel][3] = inside;
    prev[pixel][3] = inside;
    let word = |wire: &mut [u8; temporal::RESOLVE_BYTES], i: usize, v: u32| {
        wire[i * 4..(i + 1) * 4].copy_from_slice(&v.to_le_bytes())
    };
    for (i, v) in [
        (26, 2),
        (27, 1),
        (15, 0.9f32.to_bits()),
        (0, f32::NAN.to_bits()),
        (8, 0.0f32.to_bits()),
    ] {
        let mut bad = valid;
        word(&mut bad, i, v);
        run(&bad, &now, &prev, &prev_geo, [0., -1., -1., 0.], false)?;
    }
    let mut bad = valid;
    let ruf = [
        [-0.29278204f32, -0.14610215, 0.94491595],
        [0.9484121, 0.081047945, 0.3063969],
        [-0.121352784, 0.9859101, 0.114839494],
    ];
    for (j, a) in ruf.into_iter().enumerate() {
        for (i, v) in a.into_iter().enumerate() {
            word(&mut bad, 8 + j * 4 + i, v.to_bits());
        }
    }
    run(&bad, &now, &prev, &prev_geo, [0., -1., -1., 0.], false)?;
    let mut bad = valid;
    word(&mut bad, 24, extent[0] + 1);
    run(&bad, &now, &prev, &prev_geo, [0.; 4], true)?;
    println!(
        "PASS cloud-resolve-defence opacity_binary32_adjacent=3 prior_rejection=4 malformed_wire=6 dimension_sentinel=1 foreign_view_backing=2"
    );
    Ok(())
}
