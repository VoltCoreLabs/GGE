//! Closed ambient-only AO then joint diffuse composition over one actual
//! current SharedSurfaceGeometry source. Existing native shader programs and
//! their ABI are unchanged. Internal color domains confer no game authority.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Surface {
    producer: PassId,
    depth: ResourceId,
    normal: ResourceId,
}
struct Lineage<'a, 'r> {
    plan: &'a CheckedExecutionPlan,
    recipes: &'a [PassRecipe<'r>],
    error: GraphError,
}
impl Lineage<'_, '_> {
    fn writer(&self, id: ResourceId) -> Result<&PlannedPass, GraphError> {
        self.plan
            .passes()
            .iter()
            .find(|p| {
                p.ports()
                    .iter()
                    .any(|q| q.id == id && q.role == PortRole::Write)
            })
            .ok_or(self.error)
    }
    fn recipe(&self, p: &PlannedPass) -> Result<PassRecipe<'_>, GraphError> {
        self.recipes
            .iter()
            .find(|r| r.key() == (self.plan.id(), p.id()))
            .copied()
            .ok_or(self.error)
    }
    fn storage(&self, id: ResourceId) -> Option<Storage> {
        self.plan
            .resources()
            .iter()
            .find(|r| r.resource.id == id)
            .map(|r| r.resource.storage)
    }
    fn input(&self, id: ResourceId) -> bool {
        matches!(self.storage(id), Some(Storage::Input { .. }))
    }
    fn scratch(&self, id: ResourceId) -> bool {
        matches!(
            self.storage(id),
            Some(Storage::Retained | Storage::Transient)
        )
    }
    fn next(&self, id: ResourceId) -> bool {
        self.storage(id) == Some(Storage::NextHistory)
    }
    fn surface(
        &self,
        depth: ResourceId,
        normal: ResourceId,
        albedo: Option<ResourceId>,
    ) -> Result<Surface, GraphError> {
        let p = self.writer(depth)?;
        let [n, _, _, a, d] = p.ports() else {
            return Err(self.error);
        };
        if !matches!(self.recipe(p)?, PassRecipe::SharedSurfaceGeometry(_))
            || d.id != depth
            || n.id != normal
            || self.writer(normal)?.id() != p.id()
            || albedo.is_some_and(|id| id != a.id)
        {
            return Err(self.error);
        }
        Ok(Surface {
            producer: p.id(),
            depth,
            normal,
        })
    }
    fn ao_surface(&self, resolved: ResourceId) -> Result<Surface, GraphError> {
        let resolve = self.writer(resolved)?;
        let [fresh, pos, normal, out, _] = resolve.ports() else {
            return Err(self.error);
        };
        if !matches!(
            self.recipe(resolve)?,
            PassRecipe::AmbientOcclusionResolve(_)
        ) || out.id != resolved
        {
            return Err(self.error);
        }
        let gather = self.writer(fresh.id)?;
        let [depth, gn, gf, gp] = gather.ports() else {
            return Err(self.error);
        };
        if !matches!(self.recipe(gather)?, PassRecipe::AmbientOcclusionGather(_))
            || self.writer(pos.id)?.id() != gather.id()
            || gf.id != fresh.id
            || gp.id != pos.id
            || gn.id != normal.id
        {
            return Err(self.error);
        }
        self.surface(depth.id, normal.id, None)
    }
    fn diffuse_surface(&self, bounce: ResourceId, sky: ResourceId) -> Result<Surface, GraphError> {
        let resolve = self.writer(bounce)?;
        let [fb, fs, depth, normal, albedo, ob, os, _] = resolve.ports() else {
            return Err(self.error);
        };
        if !matches!(self.recipe(resolve)?, PassRecipe::DiffuseResolve(_))
            || self.writer(sky)?.id() != resolve.id()
            || ob.id != bounce
            || os.id != sky
        {
            return Err(self.error);
        }
        let gather = self.writer(fb.id)?;
        let [gd, gn, _, ga, _, gb, gs, _] = gather.ports() else {
            return Err(self.error);
        };
        if !matches!(self.recipe(gather)?, PassRecipe::DiffuseGather(_))
            || self.writer(fs.id)?.id() != gather.id()
            || gb.id != fb.id
            || gs.id != fs.id
            || [gd.id, gn.id, ga.id] != [depth.id, normal.id, albedo.id]
        {
            return Err(self.error);
        }
        self.surface(depth.id, normal.id, Some(albedo.id))
    }
    /// The one actual AO→GI output is not retaggable as an arbitrary HDR
    /// source. Resolve its exact producers and sealed common surface.
    fn layered_surface(&self, id: ResourceId) -> Result<Surface, GraphError> {
        let diffuse = self.writer(id)?;
        let [adjusted, bounce, sky, out] = diffuse.ports() else {
            return Err(self.error);
        };
        if !matches!(
            self.recipe(diffuse)?,
            PassRecipe::LayeredDiffuseComposite(_)
        ) || out.id != id
        {
            return Err(self.error);
        }
        let ambient = self.writer(adjusted.id)?;
        let [_, _, ao_resolved, adjusted_out] = ambient.ports() else {
            return Err(self.error);
        };
        if !matches!(
            self.recipe(ambient)?,
            PassRecipe::LayeredAmbientComposite(_)
        ) || adjusted_out.id != adjusted.id
        {
            return Err(self.error);
        }
        let a = self.ao_surface(ao_resolved.id)?;
        if a != self.diffuse_surface(bounce.id, sky.id)? {
            return Err(self.error);
        }
        Ok(a)
    }
}
/// The actual reflection trace reads the exact layered producer's HDR,
/// D32, normal and explicitly authored material on the SAME current surface.
pub(super) fn check_reflection_source(
    plan: &CheckedExecutionPlan,
    pass: &PlannedPass,
    registered: &[PassRecipe<'_>],
) -> Result<(), GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let [depth, normal, material, base, _, _] = pass.ports() else {
        return Err(error);
    };
    let l = Lineage {
        plan,
        recipes: registered,
        error,
    };
    let shared = l.surface(depth.id, normal.id, None)?;
    let geometry = l.writer(depth.id)?;
    if shared != l.layered_surface(base.id)?
        || geometry.ports().get(2).map(|p| p.id) != Some(material.id)
        || l.writer(material.id)?.id() != geometry.id()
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
    recipe: ComputeRecipe<'_>,
    registered: &[PassRecipe<'_>],
) -> Result<[u32; 3], GraphError> {
    let error = GraphError::InvalidRecipe(plan.id(), pass.id());
    let [base, second, third, out] = pass.ports() else {
        return Err(error);
    };
    let extent = [base.shape.width, base.shape.height];
    if extent.iter().any(|v| !(1..=4096).contains(v))
        || extent[0].checked_mul(extent[1]).is_none_or(|n| n > 262144)
        || pass.ports().iter().any(|p| {
            p.shape.samples != 1
                || p.shape.format != Format::Rgba32Float
                || [p.shape.width, p.shape.height] != extent
        })
        || recipe.threads != [8, 8]
        || !recipe.classes.is_empty()
        || !recipe.constants.is_empty()
        || !recipe.samplers.is_empty()
        || !same(device, &native(unsafe { recipe.shader.GetDevice() })?)?
    {
        return Err(error);
    }
    let read = |p: &PlannedPort, domain| p.role == PortRole::Read && p.shape.domain == domain;
    let write = |p: &PlannedPort, domain| p.role == PortRole::Write && p.shape.domain == domain;
    let l = Lineage {
        plan,
        recipes: registered,
        error,
    };
    match selected {
        PassRecipe::LayeredAmbientComposite(_) => {
            if !read(base, Domain::SceneLinearRec709)
                || !read(second, Domain::DiffuseAmbient)
                || !read(third, Domain::AmbientOcclusionFactor)
                || !write(out, Domain::AmbientAdjustedLinear)
                || !l.input(base.id)
                || !l.input(second.id)
                || !l.next(third.id)
                || !l.scratch(out.id)
            {
                return Err(error);
            }
            l.ao_surface(third.id)?;
        }
        PassRecipe::LayeredDiffuseComposite(_) => {
            if !read(base, Domain::AmbientAdjustedLinear)
                || !read(second, Domain::DiffuseBounceSignal)
                || !read(third, Domain::DiffuseSkySignal)
                || !write(out, Domain::AoDiffuseLinear)
                || !l.scratch(base.id)
                || !l.next(second.id)
                || !l.next(third.id)
                || !l.scratch(out.id)
            {
                return Err(error);
            }
            let ambient = l.writer(base.id)?;
            let [_, _, ao_resolved, adjusted] = ambient.ports() else {
                return Err(error);
            };
            if !matches!(l.recipe(ambient)?, PassRecipe::LayeredAmbientComposite(_))
                || adjusted.id != base.id
                || l.ao_surface(ao_resolved.id)? != l.diffuse_surface(second.id, third.id)?
            {
                return Err(error);
            }
        }
        _ => return Err(error),
    }
    Ok([extent[0].div_ceil(8), extent[1].div_ceil(8), 1])
}
/// This first layered family has exactly one ordered pair per active plan and
/// exclusively cold AO/GI history. If the optional final reflection pair
/// is selected it also requires cold SSR. Old unlayered families are unchanged.
pub(super) fn check_family(
    plans: &[CheckedExecutionPlan],
    recipes: &[PassRecipe<'_>],
) -> Result<(), GraphError> {
    let any = recipes.iter().any(|r| {
        matches!(
            r,
            PassRecipe::LayeredAmbientComposite(_)
                | PassRecipe::LayeredDiffuseComposite(_)
                | PassRecipe::LayeredReflectionTrace(_)
                | PassRecipe::LayeredReflectionComposite(_)
        )
    });
    if !any {
        return Ok(());
    }
    let any_reflection = recipes.iter().any(|r| {
        matches!(
            r,
            PassRecipe::LayeredReflectionTrace(_) | PassRecipe::LayeredReflectionComposite(_)
        )
    });
    for plan in plans {
        let ambient = recipes
            .iter()
            .filter(|r| matches!(r,PassRecipe::LayeredAmbientComposite(v) if v.plan==plan.id()))
            .count();
        let diffuse = recipes
            .iter()
            .filter(|r| matches!(r,PassRecipe::LayeredDiffuseComposite(v) if v.plan==plan.id()))
            .count();
        let trace = recipes
            .iter()
            .filter(|r| matches!(r, PassRecipe::LayeredReflectionTrace(v) if v.plan == plan.id()))
            .count();
        let composite = recipes
            .iter()
            .filter(
                |r| matches!(r, PassRecipe::LayeredReflectionComposite(v) if v.plan == plan.id()),
            )
            .count();
        if ambient != diffuse
            || ambient > 1
            || trace != composite
            || trace > 1
            || (trace != 0 && ambient != 1)
        {
            return Err(GraphError::RecipeCount);
        }
        for p in plan.passes() {
            if recipes.iter().any(|r| {
                r.key() == (plan.id(), p.id())
                    && ((matches!(r, PassRecipe::AmbientOcclusionResolve(_))
                        && p.ports().len() != 5)
                        || (matches!(r, PassRecipe::DiffuseResolve(_)) && p.ports().len() != 8)
                        || (any_reflection
                            && matches!(r, PassRecipe::ReflectionResolve(_))
                            && p.ports().len() != 7))
            }) {
                return Err(GraphError::InvalidRecipe(plan.id(), p.id()));
            }
        }
    }
    Ok(())
}
