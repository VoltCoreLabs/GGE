//! Exact snapshots of only the declared per-stage slots, plus typed shader/class bindings.
use super::{Bindings, PassError, Range, Shader};
use crate::hazards::{CB, SRV};
use windows::Win32::Graphics::Direct3D11::*;

pub(super) const SAMPLER: usize = D3D11_COMMONSHADER_SAMPLER_SLOT_COUNT as usize;
const CLASSES: usize = 256;

pub(super) struct Classes<S> {
    shader: Option<S>,
    instances: [Option<ID3D11ClassInstance>; CLASSES],
    count: usize,
}
impl<S> Classes<S> {
    pub(super) fn capture(
        get: impl FnOnce(*mut Option<S>, *mut Option<ID3D11ClassInstance>, *mut u32),
    ) -> Result<Self, PassError> {
        let mut this = Self {
            shader: None,
            instances: std::array::from_fn(|_| None),
            count: 0,
        };
        let mut count = CLASSES as u32;
        get(&mut this.shader, this.instances.as_mut_ptr(), &mut count);
        if count as usize > CLASSES {
            return Err(PassError::UnexpectedCount);
        }
        this.count = count as usize;
        Ok(this)
    }
    pub(super) fn shader(&self) -> Option<&S> {
        self.shader.as_ref()
    }
    pub(super) fn slots(&self) -> Option<&[Option<ID3D11ClassInstance>]> {
        (self.count != 0).then_some(&self.instances[..self.count])
    }
}

#[derive(Clone, Copy)]
pub(super) enum Stage {
    Vertex,
    Pixel,
    Compute,
}
impl Stage {
    fn get_srvs(
        self,
        ctx: &ID3D11DeviceContext,
        start: u32,
        slots: &mut [Option<ID3D11ShaderResourceView>],
    ) {
        // SAFETY: bounded slots and live serialized immediate context under PassScope.
        unsafe {
            match self {
                Self::Vertex => ctx.VSGetShaderResources(start, Some(slots)),
                Self::Pixel => ctx.PSGetShaderResources(start, Some(slots)),
                Self::Compute => ctx.CSGetShaderResources(start, Some(slots)),
            }
        }
    }
    fn get_cb(self, ctx: &ID3D11DeviceContext, start: u32, slots: &mut [Option<ID3D11Buffer>]) {
        // SAFETY: as above.
        unsafe {
            match self {
                Self::Vertex => ctx.VSGetConstantBuffers(start, Some(slots)),
                Self::Pixel => ctx.PSGetConstantBuffers(start, Some(slots)),
                Self::Compute => ctx.CSGetConstantBuffers(start, Some(slots)),
            }
        }
    }
    fn get_cb1(
        self,
        ctx: &ID3D11DeviceContext1,
        start: u32,
        slots: &mut [Option<ID3D11Buffer>],
        first: &mut [u32],
        count: &mut [u32],
    ) {
        // SAFETY: all three initialized arrays have the same exact bounded count.
        unsafe {
            let n = slots.len() as u32;
            let (slots, first, count) = (
                Some(slots.as_mut_ptr()),
                Some(first.as_mut_ptr()),
                Some(count.as_mut_ptr()),
            );
            match self {
                Self::Vertex => ctx.VSGetConstantBuffers1(start, n, slots, first, count),
                Self::Pixel => ctx.PSGetConstantBuffers1(start, n, slots, first, count),
                Self::Compute => ctx.CSGetConstantBuffers1(start, n, slots, first, count),
            }
        }
    }
    fn get_samplers(
        self,
        ctx: &ID3D11DeviceContext,
        start: u32,
        slots: &mut [Option<ID3D11SamplerState>],
    ) {
        // SAFETY: bounded sampler slots.
        unsafe {
            match self {
                Self::Vertex => ctx.VSGetSamplers(start, Some(slots)),
                Self::Pixel => ctx.PSGetSamplers(start, Some(slots)),
                Self::Compute => ctx.CSGetSamplers(start, Some(slots)),
            }
        }
    }
    fn set_srvs(
        self,
        ctx: &ID3D11DeviceContext,
        start: u32,
        slots: &[Option<ID3D11ShaderResourceView>],
    ) {
        if slots.is_empty() {
            return;
        }
        // SAFETY: all ranges/objects admitted, and old bindings captured before mutation.
        unsafe {
            match self {
                Self::Vertex => ctx.VSSetShaderResources(start, Some(slots)),
                Self::Pixel => ctx.PSSetShaderResources(start, Some(slots)),
                Self::Compute => ctx.CSSetShaderResources(start, Some(slots)),
            }
        }
    }
    fn set_cb(self, ctx: &ID3D11DeviceContext, start: u32, slots: &[Option<ID3D11Buffer>]) {
        if slots.is_empty() {
            return;
        }
        // SAFETY: exact checked constant-buffer bindings, full-buffer range.
        unsafe {
            match self {
                Self::Vertex => ctx.VSSetConstantBuffers(start, Some(slots)),
                Self::Pixel => ctx.PSSetConstantBuffers(start, Some(slots)),
                Self::Compute => ctx.CSSetConstantBuffers(start, Some(slots)),
            }
        }
    }
    fn set_cb1(
        self,
        ctx: &ID3D11DeviceContext1,
        slot: u32,
        buffer: &[Option<ID3D11Buffer>],
        first: u32,
        count: u32,
    ) {
        // SAFETY: exactly one captured non-null binding and its validated native subrange.
        unsafe {
            let buffer = Some(buffer.as_ptr());
            let first = Some(&first as *const u32);
            let count = Some(&count as *const u32);
            match self {
                Self::Vertex => ctx.VSSetConstantBuffers1(slot, 1, buffer, first, count),
                Self::Pixel => ctx.PSSetConstantBuffers1(slot, 1, buffer, first, count),
                Self::Compute => ctx.CSSetConstantBuffers1(slot, 1, buffer, first, count),
            }
        }
    }
    fn set_samplers(
        self,
        ctx: &ID3D11DeviceContext,
        start: u32,
        slots: &[Option<ID3D11SamplerState>],
    ) {
        if slots.is_empty() {
            return;
        }
        // SAFETY: checked exact bounded slice of live native objects.
        unsafe {
            match self {
                Self::Vertex => ctx.VSSetSamplers(start, Some(slots)),
                Self::Pixel => ctx.PSSetSamplers(start, Some(slots)),
                Self::Compute => ctx.CSSetSamplers(start, Some(slots)),
            }
        }
    }
    pub(super) fn bind(self, ctx: &ID3D11DeviceContext, input: &Bindings<'_>) {
        self.set_cb(ctx, input.constants.start, input.constants.values);
        self.set_srvs(ctx, input.reads.start, input.reads.values);
        self.set_samplers(ctx, input.samplers.start, input.samplers.values);
    }
}

struct Slots<T, const N: usize> {
    elements: [Option<T>; N],
    start: u32,
    len: usize,
}
impl<T, const N: usize> Slots<T, N> {
    fn new(input: &Range<'_, T>) -> Self {
        Self {
            elements: std::array::from_fn(|_| None),
            start: input.start,
            len: input.values.len(),
        }
    }
    fn as_slice(&self) -> &[Option<T>] {
        &self.elements[..self.len]
    }
    fn as_mut(&mut self) -> &mut [Option<T>] {
        &mut self.elements[..self.len]
    }
}

pub(super) struct SavedBindings {
    stage: Stage,
    constants: Slots<ID3D11Buffer, CB>,
    reads: Slots<ID3D11ShaderResourceView, SRV>,
    samplers: Slots<ID3D11SamplerState, SAMPLER>,
    first: [u32; CB],
    count: [u32; CB],
    ranged: [bool; CB],
}
impl SavedBindings {
    pub(super) fn capture(
        ctx: &ID3D11DeviceContext,
        ctx1: Option<&ID3D11DeviceContext1>,
        offsetting: bool,
        stage: Stage,
        input: &Bindings<'_>,
    ) -> Result<Self, PassError> {
        let mut this = Self {
            stage,
            constants: Slots::new(&input.constants),
            reads: Slots::new(&input.reads),
            samplers: Slots::new(&input.samplers),
            first: [0; CB],
            count: [0; CB],
            ranged: [false; CB],
        };
        let n = this.constants.len;
        if n != 0 {
            if let Some(ctx1) = ctx1 {
                stage.get_cb1(
                    ctx1,
                    this.constants.start,
                    this.constants.as_mut(),
                    &mut this.first[..n],
                    &mut this.count[..n],
                );
                for (i, buffer) in this.constants.as_slice().iter().enumerate() {
                    let Some(buffer) = buffer else {
                        continue;
                    };
                    let (first, count) = (this.first[i], this.count[i]);
                    let mut desc = D3D11_BUFFER_DESC::default();
                    // SAFETY: native AddRef'd buffer snapshot, read-only descriptor query.
                    unsafe { buffer.GetDesc(&mut desc) };
                    let full = (desc.ByteWidth / 16).min(D3D11_REQ_CONSTANT_BUFFER_ELEMENT_COUNT);
                    // On an offset-capable context restore every legal observed
                    // range verbatim, including an explicit range that happens to
                    // equal the buffer size. A base setter may otherwise expand it.
                    if offsetting
                        && first.is_multiple_of(16)
                        && count.is_multiple_of(16)
                        && count <= D3D11_REQ_CONSTANT_BUFFER_ELEMENT_COUNT
                        && first.checked_add(count).is_some()
                    {
                        this.ranged[i] = true;
                    } else if first != 0
                        || (count != full && count != D3D11_REQ_CONSTANT_BUFFER_ELEMENT_COUNT)
                    {
                        // Only the native whole-buffer base form can be reproduced
                        // without offset support (or with a non-granular full count).
                        return Err(PassError::UnrestorableConstants);
                    }
                }
            } else {
                stage.get_cb(ctx, this.constants.start, this.constants.as_mut());
            }
        }
        if this.reads.len != 0 {
            stage.get_srvs(ctx, this.reads.start, this.reads.as_mut());
        }
        if this.samplers.len != 0 {
            stage.get_samplers(ctx, this.samplers.start, this.samplers.as_mut());
        }
        Ok(this)
    }
    pub(super) fn clear_reads(&self, ctx: &ID3D11DeviceContext) {
        let empty_srvs: [Option<ID3D11ShaderResourceView>; SRV] = std::array::from_fn(|_| None);
        let empty_constants: [Option<ID3D11Buffer>; CB] = std::array::from_fn(|_| None);
        self.stage
            .set_srvs(ctx, self.reads.start, &empty_srvs[..self.reads.len]);
        self.stage.set_cb(
            ctx,
            self.constants.start,
            &empty_constants[..self.constants.len],
        );
    }
    pub(super) fn restore(&self, ctx: &ID3D11DeviceContext, ctx1: Option<&ID3D11DeviceContext1>) {
        // Restore only the originally touched slots. Constant-buffer offsets/counts
        // are not representable by the base getter alone on D3D11.1. Ranged slots
        // were explicitly admitted before mutation; all others use the base setter.
        for (i, _) in self.constants.as_slice().iter().enumerate() {
            let slot = self.constants.start + i as u32;
            let buffer = &self.constants.as_slice()[i..i + 1];
            if self.ranged[i] {
                if let Some(ctx1) = ctx1 {
                    self.stage
                        .set_cb1(ctx1, slot, buffer, self.first[i], self.count[i]);
                }
            } else {
                self.stage.set_cb(ctx, slot, buffer);
            }
        }
        self.stage
            .set_srvs(ctx, self.reads.start, self.reads.as_slice());
        self.stage
            .set_samplers(ctx, self.samplers.start, self.samplers.as_slice());
    }
}

pub(super) fn classes<'a, S>(shader: &Shader<'a, S>) -> Option<&'a [Option<ID3D11ClassInstance>]> {
    (!shader.classes.is_empty()).then_some(shader.classes)
}
