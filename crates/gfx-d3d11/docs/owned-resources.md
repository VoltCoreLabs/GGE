
### Dedicated typed G01 histogram

The additive `ResourceDesc::LuminanceHistogram` is exactly one ordinary 1 KiB
D3D11 buffer with SRV/UAV typed R32_UINT (256 elements, first element zero,
no structure stride, raw/shared flags or hidden counters). Its distinct borrowed
`NativeView::LuminanceHistogram` is not a structured buffer or texture. Setup
checks format support, exact native buffer/view descriptors, device and whole
COM identity before publishing the resource set. The normal precise generation
and logical byte cap still apply. The actual native WARP fixture independently
checks descriptor/identity, two real typed clear/readbacks and stale ticket
refusal; author cross-checks do not establish native execution. Graph stage
initialization/dispatch and actual owner submission remain independent gates.
