//! Narrow owned diffuse G03/G04 structural setup contracts. No render work,
//! native code authentication or qualified source inference in this module.
use super::*;

pub(super) fn check_geometry(
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: GraphicsRecipe<'_>,
    extent: [u32; 2],
) -> Result<(), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let [normal, motion, albedo, depth] = pass.ports() else {
        return Err(error);
    };
    let storage = |id| {
        plan.resources()
            .iter()
            .find(|p| p.resource.id == id)
            .map(|p| p.resource.storage)
    };
    if [normal, motion, albedo, depth]
        .into_iter()
        .zip([
            Domain::WorldNormalAndValid,
            Domain::UvMotionStatus,
            Domain::DiffuseAlbedo,
            Domain::DeviceDepthLess,
        ])
        .any(|(p, domain)| {
            p.role != PortRole::Write
                || p.shape.domain != domain
                || p.shape.samples != 1
                || p.shape.format
                    != if domain == Domain::DeviceDepthLess {
                        Format::R32DepthFamily
                    } else {
                        Format::Rgba32Float
                    }
        })
        || [normal, albedo, depth]
            .iter()
            .any(|p| storage(p.id) != Some(Storage::NextHistory))
        || !matches!(
            storage(motion.id),
            Some(Storage::Transient | Storage::Retained)
        )
        || r.vertex_reads != 0
        || !r.vertex_classes.is_empty()
        || !r.pixel_classes.is_empty()
        || !r.vertex_samplers.is_empty()
        || !r.pixel_samplers.is_empty()
        || extent[0] > 4096
        || extent[1] > 4096
        || extent[0].checked_mul(extent[1]).is_none_or(|n| n > 262144)
    {
        return Err(error);
    }
    Ok(())
}

pub(super) fn check_recipe(
    device: &ID3D11Device,
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    selected: PassRecipe<'_>,
    r: ComputeRecipe<'_>,
    registered: &[PassRecipe<'_>],
    lineages: &mut Vec<[HistoryLink; 5]>,
) -> Result<([u32; 3], usize), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let p = pass.ports();
    let extent = [p[0].shape.width, p[0].shape.height];
    if !(1..=4096).contains(&extent[0])
        || !(1..=4096).contains(&extent[1])
        || extent[0].checked_mul(extent[1]).is_none_or(|n| n > 262144)
        || p.iter()
            .any(|p| [p.shape.width, p.shape.height] != extent || p.shape.samples != 1)
        || r.threads != [8, 8]
        || !r.classes.is_empty()
        || !r.samplers.is_empty()
        || !same(device, &native(unsafe { r.shader.GetDevice() })?)?
    {
        return Err(error);
    }
    let is = |port: &PlannedPort, role, domain| {
        port.role == role
            && port.shape.domain == domain
            && port.shape.format
                == if domain == Domain::DeviceDepthLess {
                    Format::R32DepthFamily
                } else {
                    Format::Rgba32Float
                }
    };
    let read = |port: &PlannedPort, domain| is(port, PortRole::Read, domain);
    let write = |port: &PlannedPort, domain| is(port, PortRole::Write, domain);
    let storage = |id| {
        plan.resources()
            .iter()
            .find(|x| x.resource.id == id)
            .map(|x| x.resource.storage)
    };
    let scratch = |id| matches!(storage(id), Some(Storage::Transient | Storage::Retained));
    let next = |id| storage(id) == Some(Storage::NextHistory);
    let prior = |id| matches!(storage(id), Some(Storage::PreviousHistory { .. }));
    let input = |id| matches!(storage(id), Some(Storage::Input { .. }));
    let writer = |id| {
        plan.passes().iter().find(|x| {
            x.ports()
                .iter()
                .any(|p| p.role == PortRole::Write && p.id == id)
        })
    };
    let registered_for = |id| {
        registered
            .iter()
            .find(|recipe| recipe.key() == (plan.id(), id))
            .copied()
    };
    let link = |id| {
        plan.history()
            .iter()
            .find(|h| h.link.next == id)
            .map(|h| h.link)
            .ok_or(error)
    };
    let (constant_bytes, tail) = match selected {
        PassRecipe::DiffuseGather(_) | PassRecipe::DiffuseSpatialGather(_) => {
            let [depth, normal, direct, albedo, sky, bounce, sky_out, diag] = p else {
                return Err(error);
            };
            if !read(depth, Domain::DeviceDepthLess)
                || !read(normal, Domain::WorldNormalAndValid)
                || !read(direct, Domain::DirectDiffuseRadiance)
                || !read(albedo, Domain::DiffuseAlbedo)
                || !read(sky, Domain::VisibleSkyRadiance)
                || !write(bounce, Domain::DiffuseBounceSignal)
                || !write(sky_out, Domain::DiffuseSkySignal)
                || !write(diag, Domain::DiffuseGatherDiagnostic)
                || !next(depth.id)
                || !next(normal.id)
                || !next(albedo.id)
                || !input(direct.id)
                || !input(sky.id)
                || !scratch(bounce.id)
                || !scratch(sky_out.id)
                || !scratch(diag.id)
            {
                return Err(error);
            }
            let geo = writer(depth.id).ok_or(error)?;
            if writer(normal.id).map(|x| x.id()) != Some(geo.id())
                || writer(albedo.id).map(|x| x.id()) != Some(geo.id())
                || !matches!(
                    registered_for(geo.id()),
                    Some(PassRecipe::DiffuseGeometry(_) | PassRecipe::SharedSurfaceGeometry(_))
                )
            {
                return Err(error);
            }
            (48, 0)
        }
        PassRecipe::DiffuseResolve(_) | PassRecipe::DiffuseSpatialResolve(_) => {
            let spatial = matches!(selected, PassRecipe::DiffuseSpatialResolve(_));
            let (
                fresh_bounce,
                fresh_sky,
                depth,
                normal,
                albedo,
                motion,
                previous,
                bounce,
                sky,
                diag,
                tail,
            ) = match p {
                [b, s, d, n, a, ob, os, g] => (b, s, d, n, a, None, None, ob, os, g, 6),
                [b, s, d, n, a, v, pb, ps, pd, pn, pa, ob, os, g] => (
                    b,
                    s,
                    d,
                    n,
                    a,
                    Some(v),
                    Some([pb, ps, pd, pn, pa]),
                    ob,
                    os,
                    g,
                    0,
                ),
                _ => return Err(error),
            };
            if !read(fresh_bounce, Domain::DiffuseBounceSignal)
                || !read(fresh_sky, Domain::DiffuseSkySignal)
                || !read(depth, Domain::DeviceDepthLess)
                || !read(normal, Domain::WorldNormalAndValid)
                || !read(albedo, Domain::DiffuseAlbedo)
                || !write(bounce, Domain::DiffuseBounceSignal)
                || !write(sky, Domain::DiffuseSkySignal)
                || !write(diag, Domain::DiffuseTemporalDiagnostic)
                || !scratch(fresh_bounce.id)
                || !scratch(fresh_sky.id)
                || !next(depth.id)
                || !next(normal.id)
                || !next(albedo.id)
                || !next(bounce.id)
                || !next(sky.id)
                || !scratch(diag.id)
            {
                return Err(error);
            }
            let gather = writer(fresh_bounce.id).ok_or(error)?;
            let valid_gather = if spatial {
                matches!(
                    registered_for(gather.id()),
                    Some(PassRecipe::DiffuseSpatialGather(_))
                )
            } else {
                matches!(
                    registered_for(gather.id()),
                    Some(PassRecipe::DiffuseGather(_) | PassRecipe::DiffuseHierarchyGather(_))
                )
            };
            if writer(fresh_sky.id).map(|x| x.id()) != Some(gather.id()) || !valid_gather {
                return Err(error);
            }
            let (gd, gn, ga) = match gather.ports() {
                [gd, gn, _, ga, _, _, _, _] => (gd, gn, ga),
                [gd, gn, _, ga, _, _, _, _, _, _, _, _]
                    if previous.is_none()
                        && matches!(
                            registered_for(gather.id()),
                            Some(PassRecipe::DiffuseHierarchyGather(_))
                        ) =>
                {
                    (gd, gn, ga)
                }
                _ => return Err(error),
            };
            if [gd.id, gn.id, ga.id] != [depth.id, normal.id, albedo.id] {
                return Err(error);
            }
            let lineage = [
                link(bounce.id)?,
                link(sky.id)?,
                link(depth.id)?,
                link(normal.id)?,
                link(albedo.id)?,
            ];
            // Either previously registered lane fixes the whole jointly
            // committed geometry tuple, including cold without prior inputs.
            if let Some(old) = lineages
                .iter()
                .find(|old| old[0].key == lineage[0].key || old[1].key == lineage[1].key)
            {
                if *old != lineage {
                    return Err(error);
                }
            } else {
                lineages.push(lineage);
            }
            if let (Some(motion), Some(previous)) = (motion, previous) {
                if !read(motion, Domain::UvMotionStatus)
                    || writer(motion.id).map(|x| x.id()) != writer(depth.id).map(|x| x.id())
                {
                    return Err(error);
                }
                for ((port, domain), pair) in previous
                    .into_iter()
                    .zip([
                        Domain::DiffuseBounceSignal,
                        Domain::DiffuseSkySignal,
                        Domain::DeviceDepthLess,
                        Domain::WorldNormalAndValid,
                        Domain::DiffuseAlbedo,
                    ])
                    .zip(lineage)
                {
                    if !read(port, domain) || !prior(port.id) || pair.previous != port.id {
                        return Err(error);
                    }
                }
            }
            (64, tail)
        }
        PassRecipe::DiffuseComposite(_) => {
            let [base, bounce, sky, out] = p else {
                return Err(error);
            };
            if !read(base, Domain::SceneLinearRec709)
                || !read(bounce, Domain::DiffuseBounceSignal)
                || !read(sky, Domain::DiffuseSkySignal)
                || !write(out, Domain::SceneLinearRec709)
                || !input(base.id)
                || !next(bounce.id)
                || !next(sky.id)
            {
                return Err(error);
            }
            let resolve = writer(bounce.id).ok_or(error)?;
            if writer(sky.id).map(|x| x.id()) != Some(resolve.id())
                || !matches!(
                    registered_for(resolve.id()),
                    Some(PassRecipe::DiffuseResolve(_))
                )
            {
                return Err(error);
            }
            (0, 0)
        }
        _ => return Err(error),
    };
    if constant_bytes == 0 {
        if !r.constants.is_empty() {
            return Err(error);
        }
    } else {
        let [Some(cb)] = r.constants else {
            return Err(error);
        };
        let mut desc = D3D11_BUFFER_DESC::default();
        unsafe { cb.GetDesc(&mut desc) };
        if desc.ByteWidth != constant_bytes
            || desc.BindFlags != D3D11_BIND_CONSTANT_BUFFER.0 as u32
            || desc.Usage != D3D11_USAGE_DEFAULT
            || desc.CPUAccessFlags != 0
            || desc.MiscFlags != 0
            || desc.StructureByteStride != 0
            || !same(device, &native(unsafe { cb.GetDevice() })?)?
        {
            return Err(error);
        }
    }
    Ok(([extent[0].div_ceil(8), extent[1].div_ceil(8), 1], tail))
}
