//! Separate current owned G04 hemisphere ambient replacement. The source pair
//! is authored together: original = known residual + actual prior additive
//! ambient. Nothing is inferred from arbitrary RGB or another effect.
use super::*;
use gge_shader_pack::{hemisphere_ambient as hemi, verify_hemisphere_ambient_owned_bundle};
use std::path::Path;

const UPPER: [f32; 3] = [1., 0.5, 0.25];
const LOWER: [f32; 3] = [0.25, 0.5, 1.];
const STRENGTH: f32 = 0.75;
pub const CANCELLATION: usize = 7;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AuthoredPixel {
    pub original: [f32; 4],
    pub normal: [f32; 4],
    pub albedo: [f32; 4],
    pub prior: [f32; 4],
    pub visibility: [f32; 4],
}
/// Fixed legitimate owned plane receivers, known additive prior and separate
/// residual. The cosine-weighted upper/lower visibility is authored per
/// receiver normal, not derived from depth, color or an AO output.
pub fn authored_chart() -> [AuthoredPixel; COUNT] {
    std::array::from_fn(|i| {
        let residual = [0.375, 0.25, 0.5, [0.25, 0.5, 0.75, 1.][i % 4]];
        let (normal, prior, visibility) = if i == CANCELLATION {
            // Exact prior == target at a wall receiver with 0.5/0.5 visibility.
            (
                [0., 0., -1., 1.],
                [0.15625, 0.1875, 0.078125, 0.],
                [0.5, 0.5, 0., 1.],
            )
        } else {
            let normal = [[0., 0.6, -0.8, 1.], [0., -0.6, -0.8, 1.], [0., 0., -1., 1.]][i % 3];
            let visibility = if i == COUNT - 1 {
                [0., 0., 0., 1.]
            } else if i.is_multiple_of(2) {
                [0.75, 0.5, 0., 1.]
            } else {
                [0.25, 0.75, 0., 1.]
            };
            (normal, [0.125, 0.125, 0.125, 0.], visibility)
        };
        AuthoredPixel {
            original: [
                residual[0] + prior[0],
                residual[1] + prior[1],
                residual[2] + prior[2],
                residual[3],
            ],
            normal,
            albedo: [0.5, 0.75, 0.25, 1.],
            prior,
            visibility,
        }
    })
}

#[derive(Debug)]
pub enum Failure {
    Owner(Error),
    Planner(hemi::Error),
    Controls(HemisphereAmbientControlError),
}
impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Owner(error)
    }
}
impl From<ArenaError> for Failure {
    fn from(error: ArenaError) -> Self {
        Self::Owner(Error::Arena(error))
    }
}
impl From<GraphError> for Failure {
    fn from(error: GraphError) -> Self {
        Self::Owner(Error::Graph(error))
    }
}
impl From<hemi::Error> for Failure {
    fn from(error: hemi::Error) -> Self {
        Self::Planner(error)
    }
}
impl From<HemisphereAmbientControlError> for Failure {
    fn from(error: HemisphereAmbientControlError) -> Self {
        Self::Controls(error)
    }
}
impl Failure {
    pub fn is_request_refusal(&self) -> bool {
        matches!(self, Self::Owner(error) if error.is_request_refusal())
    }
}

fn ambient_plan(id: PlanId) -> Result<CheckedExecutionPlan, Error> {
    let domains = [
        Domain::SceneLinearRec709,
        Domain::HemisphereAmbientDepth,
        Domain::HemisphereAmbientNormal,
        Domain::HemisphereAmbientAlbedo,
        Domain::HemisphereAmbientPrior,
        Domain::HemisphereAmbientVisibility,
        Domain::SceneLinearRec709,
        Domain::HemisphereAmbientTarget,
        Domain::HemisphereAmbientDiagnostic,
    ];
    let resources = std::array::from_fn::<_, 9, _>(|i| Resource {
        id: ResourceId(i as u16),
        shape: Shape {
            width: W,
            height: H,
            samples: 1,
            format: if i == 1 {
                Format::R32DepthFamily
            } else {
                Format::Rgba32Float
            },
            domain: domains[i],
        },
        storage: if i < 6 {
            Storage::Input {
                backing: 11 + i as u64,
            }
        } else {
            Storage::Retained
        },
    });
    let ports = resources.map(|r| Port {
        id: r.id,
        expected: r.shape,
    });
    let active = Variant::new(1).ok_or(Error::Plan)?;
    let v = Variant::new(id.0).ok_or(Error::Plan)?;
    let passes = [Pass {
        id: PASS,
        name: "owned current hemisphere ambient",
        reads: &ports[..6],
        writes: &ports[6..],
        after: &[],
        variants: Variants::only(active),
    }];
    let (exports, mode) = if id == OFF {
        (
            [ResourceId(0)],
            Mode::Bypass {
                original: ResourceId(0),
            },
        )
    } else {
        ([ResourceId(6)], Mode::Execute)
    };
    let compiled = compile(&resources, &passes, &exports, v).map_err(|_| Error::Plan)?;
    CheckedExecutionPlan::new(
        id,
        mode,
        PlanSpec {
            resources: &resources,
            passes: &passes,
            exports: &exports,
            history: &[],
            variant: v,
        },
        &compiled,
    )
    .map_err(|_| Error::Plan)
}
struct AmbientSetup {
    device: ID3D11Device,
    epoch: GraphEpoch,
    arena: OwnedResources,
    set: ResourceSet,
    inputs: [Input; 6],
    consumer: ID3D11Texture2D,
    shader: ID3D11ComputeShader,
    controls: HemisphereAmbientConstants,
}
impl AmbientSetup {
    fn new(
        d: &ID3D11Device,
        c: &ID3D11DeviceContext,
        generation: u64,
        verified: &[u8],
    ) -> Result<Self, Failure> {
        let owner = NEXT_OWNER
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| Error::Capacity)?;
        if generation == 0 {
            return Err(Error::Foreign.into());
        }
        let bytes = u64::from(W * H * 16 * 3);
        let mut arena =
            unsafe { OwnedResources::new(d, NonZeroU64::new(bytes).ok_or(Error::Capacity)?) }?;
        let Configured::Allocated(set) = arena.configure(
            &[ResourceDesc::Texture {
                width: W,
                height: H,
                format: TextureFormat::Rgba32Float,
                role: TextureRole::Storage,
            }; 3],
        )?
        else {
            return Err(Error::Plan.into());
        };
        let epoch = GraphEpoch {
            device_owner: owner,
            device_generation: generation,
            resource_generation: set.generation(),
        };
        let inputs = [
            Input::new(d, false)?,
            Input::new(d, true)?,
            Input::new(d, false)?,
            Input::new(d, false)?,
            Input::new(d, false)?,
            Input::new(d, false)?,
        ];
        let consumer = texture(d, DXGI_FORMAT_R32G32B32A32_FLOAT, 0)?;
        let mut shader = None;
        native(unsafe {
            d.CreateComputeShader(verified, None::<&ID3D11ClassLinkage>, Some(&mut shader))
        })?;
        let controls = unsafe { HemisphereAmbientConstants::new(c, epoch, EXTENT) }?;
        let setup = Self {
            device: d.clone(),
            epoch,
            arena,
            set,
            inputs,
            consumer,
            shader: object(shader)?,
            controls,
        };
        let stats = setup.arena.stats();
        if !stats.active || (stats.allocations, stats.logical_bytes) != (3, bytes) {
            return Err(Error::Receipt.into());
        }
        for (i, input) in setup.inputs.iter().enumerate() {
            input.view(d)?;
            if same(&input.texture, &setup.consumer)? {
                return Err(Error::Foreign.into());
            }
            for prior in &setup.inputs[..i] {
                if same(&input.texture, &prior.texture)? {
                    return Err(Error::Foreign.into());
                }
            }
        }
        native(unsafe { d.GetDeviceRemovedReason() })?;
        Ok(setup)
    }
    fn attach<'a>(&'a self, context: &'a ID3D11DeviceContext) -> Result<AmbientLab<'a>, Failure> {
        let recipe = PassRecipe::HemisphereAmbient(HemisphereAmbientRecipe {
            plan: ON,
            pass: PASS,
            shader: &self.shader,
            constants: &self.controls,
        });
        let graph = unsafe {
            GraphExecutor::attach_mixed(
                context,
                self.epoch,
                vec![ambient_plan(OFF)?, ambient_plan(ON)?],
                &[recipe],
            )
        }?;
        Ok(AmbientLab {
            setup: self,
            context,
            graph,
            planner: hemi::Planner::default(),
            last: None,
            last_session: None,
            runtime_session: None,
            poisoned: false,
        })
    }
}

/// Separate peer on one private native device. Verifies the existing bundle
/// internally before creating any native objects. No raw bytecode, device,
/// context or backing identities leave this API. Stop endpoint before callback
/// return.
/// # Safety
/// Caller attests the exact reviewed CSHemisphereAmbient program from a
/// trusted actual SDK build. Manifest integrity is not issuer or shader
/// semantic authentication. Keep the legitimate private native owner serialized;
/// do not introduce foreign/external loans or let the endpoint outlive the lab.
pub unsafe fn with_bundle<T>(
    driver: Driver,
    directory: &Path,
    work: impl for<'a> FnOnce(&mut AmbientLab<'a>) -> Result<T, String>,
) -> Result<T, String> {
    if !directory.is_absolute() {
        return Err("select an absolute trusted hemisphere development bundle".into());
    }
    let verified =
        verify_hemisphere_ambient_owned_bundle(directory).map_err(|e| format!("{e:?}"))?;
    with_owned_device(driver, "owned hemisphere", |generation, d, c| {
        let mut setup =
            AmbientSetup::new(d, c, generation, &verified).map_err(|e| format!("{e:?}"))?;
        let output = {
            let mut lab = setup.attach(c).map_err(|e| format!("{e:?}"))?;
            work(&mut lab)
        };
        if output.is_ok() {
            unsafe { setup.arena.retire_layout_unbound(setup.set, c) }
                .map_err(|e| format!("{e:?}"))?;
            let stats = setup.arena.stats();
            if stats.active
                || (stats.allocations, stats.native_refs, stats.logical_bytes) != (0, 0, 0)
            {
                return Err("owned hemisphere arena did not retire".into());
            }
        }
        output
    })
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Selection {
    Original,
    Ambient,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AmbientSubmission {
    pub frame: u64,
    pub revision: u64,
    pub selection: Selection,
}
pub struct AmbientLab<'a> {
    setup: &'a AmbientSetup,
    context: &'a ID3D11DeviceContext,
    graph: GraphExecutor<'a>,
    planner: hemi::Planner,
    last: Option<AmbientSubmission>,
    last_session: Option<SessionTicket>,
    runtime_session: Option<gge_ipc::protocol::SessionId>,
    poisoned: bool,
}
impl AmbientLab<'_> {
    pub fn counts(&self) -> (u64, u64) {
        (self.graph.issued_dispatches(), self.graph.issued_draws())
    }
    pub fn latest(&self) -> Option<AmbientSubmission> {
        self.last
    }
    pub fn submit_frame(
        &mut self,
        runtime: &mut RuntimeOwner,
    ) -> Result<AmbientSubmission, Failure> {
        if self.poisoned {
            return Err(Error::Poisoned.into());
        }
        if self
            .runtime_session
            .is_some_and(|id| id != runtime.session())
            || runtime.submitted_frames() != self.last.map_or(0, |r| r.frame)
        {
            return Err(Error::Foreign.into());
        }
        let frame = runtime
            .submitted_frames()
            .checked_add(1)
            .ok_or(Error::Capacity)?;
        let mut selected = None;
        let result = runtime.submit_frame(|preset: &Preset| -> Result<(), Failure> {
            // No SSGI/G03, AO, material, global quality or other effect route.
            if preset.schema_version() != gge_presets::SCHEMA_VERSION {
                return Err(Error::Config.into());
            }
            let effects = preset.effects().ok_or(Error::Config)?;
            let enabled = preset.master_requested() && effects.skylight.enabled;
            self.poisoned = true;
            selected = Some(self.render(frame, enabled)?);
            Ok(())
        });
        if let Err(why) = result {
            let error = match why {
                FrameError::Submit(error) => error,
                FrameError::Capacity => Error::Capacity.into(),
                FrameError::Protocol(error) => Error::Protocol(error).into(),
            };
            if !error.is_request_refusal() {
                self.poisoned = true;
            }
            return Err(error);
        }
        if runtime.submitted_frames() != frame || selected.is_none() {
            return Err(Error::Receipt.into());
        }
        let receipt = AmbientSubmission {
            frame,
            revision: runtime.revision(),
            selection: selected.expect("actual native callback"),
        };
        self.runtime_session = Some(runtime.session());
        self.last = Some(receipt);
        self.poisoned = false;
        Ok(receipt)
    }
    fn render(&mut self, frame: u64, enabled: bool) -> Result<Selection, Failure> {
        let s = self.setup;
        let seq = NonZeroU64::new(frame).ok_or(Error::Capacity)?;
        let stamp = ao::Stamp {
            generation: NonZeroU64::new(s.epoch.resource_generation).ok_or(Error::Capacity)?,
            frame: seq,
            submission: seq,
        };
        let f = hemi::Frame {
            stamp,
            extent: EXTENT,
            projection: PROJECTION,
            space: ao::Space::OwnedForwardPerspectiveFixedAxes,
            upper: UPPER,
            lower: LOWER,
            strength: STRENGTH,
        };
        native(unsafe { s.device.GetDeviceRemovedReason() })?;
        let pixels = authored_chart();
        s.inputs[0].view(&s.device)?;
        s.inputs[0].upload(self.context, &pixels.map(|p| p.original))?;
        let inputs = if enabled {
            let roles = [
                hemi::Role::OriginalWithKnownAmbient,
                hemi::Role::NativeDepth,
                hemi::Role::WorldNormal,
                hemi::Role::KnownAlbedo,
                hemi::Role::KnownPriorAmbientComponent,
                hemi::Role::OwnedHemisphereVisibility,
            ];
            let mut proven = [hemi::Proven {
                stamp,
                role: roles[0],
                view: s.inputs[0].view(&s.device)?,
            }; 6];
            for (i, p) in proven.iter_mut().enumerate() {
                *p = hemi::Proven {
                    stamp,
                    role: roles[i],
                    view: s.inputs[i].view(&s.device)?,
                };
            }
            s.inputs[1].clear(self.context, encoded(6.))?;
            s.inputs[2].upload(self.context, &pixels.map(|p| p.normal))?;
            s.inputs[3].upload(self.context, &pixels.map(|p| p.albedo))?;
            s.inputs[4].upload(self.context, &pixels.map(|p| p.prior))?;
            s.inputs[5].upload(self.context, &pixels.map(|p| p.visibility))?;
            native(unsafe { s.device.GetDeviceRemovedReason() })?;
            Some(hemi::Inputs {
                pair: hemi::KnownAmbientPair {
                    original: proven[0],
                    component: proven[4],
                },
                depth: proven[1],
                normal: proven[2],
                albedo: proven[3],
                visibility: proven[5],
            })
        } else {
            None
        };
        let work = match self.planner.plan(enabled, f, inputs)? {
            hemi::Action::Original if !enabled => None,
            hemi::Action::Apply(work) if enabled => {
                let current = std::array::from_fn(|i| HemisphereAmbientNativeInput {
                    texture: &s.inputs[i].texture,
                    srv: &s.inputs[i].srv,
                });
                // Actual current canonical six-input pins, not plan-only proof.
                unsafe {
                    s.controls
                        .update(self.context, s.epoch, frame, work, current)
                }?;
                Some(work)
            }
            _ => return Err(Error::Receipt.into()),
        };
        let mut bindings = [NativeBinding {
            id: ResourceId(0),
            declared_backing: Some(11),
            source: Source::Input {
                texture: &s.inputs[0].texture,
                srv: &s.inputs[0].srv,
                producer_epoch: s.epoch,
                producer_submission: frame,
            },
        }; 9];
        let before = self.counts();
        let bypass = work.is_none();
        let (plan, expected, length) = if bypass {
            (OFF, &s.inputs[0].texture, 1)
        } else {
            for (i, binding) in bindings[..6].iter_mut().enumerate() {
                *binding = NativeBinding {
                    id: ResourceId(i as u16),
                    declared_backing: Some(11 + i as u64),
                    source: Source::Input {
                        texture: &s.inputs[i].texture,
                        srv: &s.inputs[i].srv,
                        producer_epoch: s.epoch,
                        producer_submission: frame,
                    },
                };
            }
            for (i, binding) in bindings[6..].iter_mut().enumerate() {
                *binding = NativeBinding {
                    id: ResourceId((i + 6) as u16),
                    declared_backing: None,
                    source: Source::Arena {
                        ticket: s.arena.ticket(s.set, i)?,
                    },
                };
            }
            let NativeView::Texture { texture, .. } =
                s.arena.view(s.arena.ticket(s.set, 0)?)?.native
            else {
                return Err(Error::Receipt.into());
            };
            (ON, texture, bindings.len())
        };
        let session = {
            let receipt = unsafe {
                self.graph.execute_frame(
                    plan,
                    s.epoch,
                    frame,
                    (!bypass).then_some(&s.arena),
                    &bindings[..length],
                )
            }?;
            let logical = receipt.logical();
            if (
                logical.epoch(),
                logical.plan(),
                logical.submission(),
                logical.bypass(),
            ) != (s.epoch, plan, frame, bypass)
                || self.last_session.is_some_and(|id| id != logical.session())
                || receipt.exports().len() != 1
            {
                return Err(Error::Receipt.into());
            }
            let export = receipt.exports().next().ok_or(Error::Receipt)?;
            if export.receipt().submission() != frame
                || export.receipt().origin()
                    != if bypass {
                        ExportOrigin::OriginalInput
                    } else {
                        ExportOrigin::DeclaredWrite
                    }
                || !same(export.texture(), expected)?
                || same(export.texture(), &s.consumer)?
                || !same(
                    &native(unsafe { export.srv().GetResource() })?,
                    export.texture(),
                )?
                || !same(&native(unsafe { export.texture().GetDevice() })?, &s.device)?
                || !same(&native(unsafe { s.consumer.GetDevice() })?, &s.device)?
                || !exact_shape(descriptor(export.texture()), DXGI_FORMAT_R32G32B32A32_FLOAT)
                || !exact_shape(descriptor(&s.consumer), DXGI_FORMAT_R32G32B32A32_FLOAT)
            {
                return Err(Error::Receipt.into());
            }
            unsafe {
                self.context.CopyResource(&s.consumer, export.texture());
                self.context.Flush();
            }
            native(unsafe { s.device.GetDeviceRemovedReason() })?;
            logical.session()
        };
        let dispatches = before
            .0
            .checked_add(u64::from(!bypass))
            .ok_or(Error::Capacity)?;
        if self.counts() != (dispatches, before.1) {
            return Err(Error::Receipt.into());
        }
        if let Some(w) = work {
            self.planner.commit(w)?;
        }
        if self.planner.committed() != work {
            return Err(Error::Receipt.into());
        }
        self.last_session = Some(session);
        Ok(if bypass {
            Selection::Original
        } else {
            Selection::Ambient
        })
    }
    /// Explicit potentially blocking native diagnostic outside live submission.
    pub fn readback(&self) -> Result<[[f32; 4]; COUNT], Failure> {
        if self.poisoned {
            return Err(Error::Poisoned.into());
        }
        self.last.ok_or(Error::Receipt)?;
        Ok(readback_hdr(
            &self.setup.device,
            self.context,
            &self.setup.consumer,
        )?)
    }
}
