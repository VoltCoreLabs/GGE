//! Narrow owned directional contact-shadow graph setup contracts.
//! No game/material inference, native shader authentication or draw here.
use super::*;

pub(super) fn check_geometry(
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    r: GraphicsRecipe<'_>,
    extent: [u32; 2],
) -> Result<(), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let [normal, motion, mask, depth] = pass.ports() else {
        return Err(error);
    };
    let storage = |id| {
        plan.resources()
            .iter()
            .find(|p| p.resource.id == id)
            .map(|p| p.resource.storage)
    };
    if [normal, motion, mask, depth]
        .into_iter()
        .zip([
            Domain::WorldNormalAndValid,
            Domain::UvMotionStatus,
            Domain::ContactMask,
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
        || [normal, mask, depth]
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
            .any(|port| [port.shape.width, port.shape.height] != extent || port.shape.samples != 1)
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
        PassRecipe::ContactTrace(_) => {
            let [depth, normal, material, direct, base, fresh, hit, diag] = p else {
                return Err(error);
            };
            if !read(depth, Domain::DeviceDepthLess)
                || !read(normal, Domain::WorldNormalAndValid)
                || !read(material, Domain::ContactMask)
                || !read(direct, Domain::ContactDirectComponent)
                || !read(base, Domain::SceneLinearRec709)
                || !write(diag, Domain::ContactTraceDiagnostic)
                || !write(fresh, Domain::ContactShadowSignal)
                || !write(hit, Domain::ContactBlocker)
                || !next(depth.id)
                || !next(normal.id)
                || !next(material.id)
                || !input(base.id)
                || !input(direct.id)
                || !scratch(diag.id)
                || !scratch(fresh.id)
                || !next(hit.id)
            {
                return Err(error);
            }
            let geo = writer(depth.id).ok_or(error)?;
            if writer(normal.id).map(|x| x.id()) != Some(geo.id())
                || writer(material.id).map(|x| x.id()) != Some(geo.id())
                || !matches!(
                    registered_for(geo.id()),
                    Some(PassRecipe::ContactGeometry(_))
                )
            {
                return Err(error);
            }
            (64, 0)
        }
        PassRecipe::ContactResolve(_) => {
            let (fresh, hit, depth, normal, material, motion, previous, resolved, diag, tail) =
                match p {
                    [f, h, d, n, m, o, g] => (f, h, d, n, m, None, None, o, g, 6),
                    [f, h, d, n, m, v, pr, ph, pd, pn, pm, o, g] => {
                        (f, h, d, n, m, Some(v), Some([pr, ph, pd, pn, pm]), o, g, 0)
                    }
                    _ => return Err(error),
                };
            if !read(fresh, Domain::ContactShadowSignal)
                || !read(hit, Domain::ContactBlocker)
                || !read(depth, Domain::DeviceDepthLess)
                || !read(normal, Domain::WorldNormalAndValid)
                || !read(material, Domain::ContactMask)
                || !write(resolved, Domain::ContactShadowSignal)
                || !write(diag, Domain::ContactTemporalDiagnostic)
                || !scratch(fresh.id)
                || !next(hit.id)
                || !next(depth.id)
                || !next(normal.id)
                || !next(material.id)
                || !next(resolved.id)
                || !scratch(diag.id)
            {
                return Err(error);
            }
            let trace = writer(fresh.id).ok_or(error)?;
            if writer(hit.id).map(|x| x.id()) != Some(trace.id())
                || !matches!(
                    registered_for(trace.id()),
                    Some(PassRecipe::ContactTrace(_))
                )
            {
                return Err(error);
            }
            let [td, tn, tm, _, _, _, _, _] = trace.ports() else {
                return Err(error);
            };
            if [td.id, tn.id, tm.id] != [depth.id, normal.id, material.id] {
                return Err(error);
            }
            let lineage = [
                link(resolved.id)?,
                link(hit.id)?,
                link(depth.id)?,
                link(normal.id)?,
                link(material.id)?,
            ];
            if let Some(old) = lineages.iter().find(|old| old[0].key == lineage[0].key) {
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
                        Domain::ContactShadowSignal,
                        Domain::ContactBlocker,
                        Domain::DeviceDepthLess,
                        Domain::WorldNormalAndValid,
                        Domain::ContactMask,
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
        PassRecipe::ContactComposite(_) => {
            let [base, direct, material, resolved, out] = p else {
                return Err(error);
            };
            if !read(base, Domain::SceneLinearRec709)
                || !read(direct, Domain::ContactDirectComponent)
                || !read(material, Domain::ContactMask)
                || !write(out, Domain::SceneLinearRec709)
                || !input(base.id)
                || !input(direct.id)
                || !next(material.id)
            {
                return Err(error);
            }
            let producer = writer(resolved.id).ok_or(error)?;
            match registered_for(producer.id()) {
                Some(PassRecipe::ContactResolve(_))
                    if read(resolved, Domain::ContactShadowSignal) && next(resolved.id) =>
                {
                    let rp = producer.ports();
                    if rp.get(4).map(|x| x.id) != Some(material.id) {
                        return Err(error);
                    }
                    let trace = writer(rp[0].id).ok_or(error)?;
                    if !matches!(
                        registered_for(trace.id()),
                        Some(PassRecipe::ContactTrace(_))
                    ) || trace.ports().get(3).map(|x| x.id) != Some(direct.id)
                        || trace.ports().get(4).map(|x| x.id) != Some(base.id)
                    {
                        return Err(error);
                    }
                }
                Some(PassRecipe::ContactDiskTrace(_))
                    if read(resolved, Domain::ContactDiskSignal) && scratch(resolved.id) =>
                {
                    let dp = producer.ports();
                    if !dp.get(2..5).is_some_and(|ports| {
                        ports
                            .iter()
                            .map(|p| p.id)
                            .eq([material.id, direct.id, base.id])
                    }) {
                        return Err(error);
                    }
                }
                _ => return Err(error),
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
