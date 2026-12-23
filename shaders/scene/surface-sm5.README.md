# Surface/motion fixture: gge.d3d11.surface-motion.v1

GGE-owned stand-alone D3D11 test scene for **static world geometry and camera motion**.
Not a temporal filter, motion for animated objects, or a GTA capability claim.
No old scene/copy shaders are replaced. Both MRTs are R32G32B32A32_FLOAT.

- Input triangle-list VB stays at stride 40. Only POSITION0 (float3 @0) and
  NORMAL0 (float3 @12) are consumed. World positions/normals, left-handed +Z.
- b0 VS/PS: row-major CurrentVP @0 (64 B), PreviousVP @64 (64 B), controls @128
  (16 B): [historyValid, width, height, maxNormalizedDepthError], e.g. [1,64,64,0.0035].
  Matrices multiply row vectors. Do not copy previous-camera data across cuts/resizes.
- SV_Target0 is normalized signed XYZ world normal and A=1 for a finite nonzero
  normal. Invalid normal/background is (0,0,0,0); no fallback invented.
- SV_Target1 is (previousUV-currentUV, valid, reason). UV is normalized with y
  down. Reasons: 0=background (clear), 1=no history, 2=invalid clip/extent,
  3=missing previous surface/depth mismatch, 4=valid correspondence. Reasons
  0–3 carry zero motion and zero validity. Clip is D3D NDC z in [0,1]; UV bounds
  are half-open to reject edge overflow rather than silently clamping.
- Clear both MRTs to zero and current depth to 1; conventional LESS + writes,
  no blending, no multisampling. Start/no history/camera cut: bind
  PSNoHistory, which contains no SRV. For matching previous history use PSHistory
  with t0 as the R32_FLOAT SRV of **a different, completed previous** R32_TYPELESS
  depth texture; current D32_FLOAT DSV must not alias it. Sample texel
  floor(previousUV*extent) at mip0, no sampler. Normals and clip varyings use
  perspective-correct interpolation. Prior clear (exactly 1) is invalid even at
  the far plane. Reject size mismatch before Load; host treats mismatch as a
  binding error, never a successful sample. This nearest-depth test is deliberately
  conservative, not object-identity disambiguation.
- Programs: surface_vs.dxbc (VSMain/vs_5_0), surface_no_history_ps.dxbc
  (PSNoHistory/ps_5_0), surface_history_ps.dxbc (PSHistory/ps_5_0).
  Use the matching manifest and verified bytes, not a file from another bundle.

Expected pipeline evidence is independently measured from actual MRT and D32
readbacks over several frames. Compiling these HLSL programs proves no visual
quality, GPU timing, gameplay support, or general TAA/motion-vector correctness.
