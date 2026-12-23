// Original GGE stand-alone SDR preview (MIT). Only explicit scene-linear Rec.709 input.
// t0 must be R32G32B32A32_FLOAT; output must be R8G8B8A8_UNORM, never an sRGB RTV.
Texture2D<float4> SceneLinear : register(t0);
#ifdef GGE_AUTO_EXPOSURE_COMPOSITE
Texture2D<float4> ResolvedExposure : register(t1);
#endif

float neutralPeak(float x)
{
    // Match identity and its derivative at 0.25, and 1 with zero slope at 4.
    if (x <= 0.25) return x;
    if (x >= 4.0) return 1.0;
    float t = (4.0 - x) / 3.75;
    float t2 = t*t;
    return 1.0 - 0.75 * t2*t2*t;
}

float srgb(float x)
{
    return x <= 0.0031308 ? 12.92*x : 1.055*pow(abs(x), 1.0/2.4) - 0.055;
}

float4 PSPreviewSDR(float4 screen : SV_Position) : SV_Target0
{
    const float4 v=SceneLinear.Load(int3(int2(screen.xy),0));
    // A bad sample does not overwrite the diagnostic preview target.
    if (!all(isfinite(v)) || any(v.rgb < 0.0) || v.a < 0.0 || v.a > 1.0) discard;
    const float peak=max(v.r,max(v.g,v.b));
#ifdef GGE_AUTO_EXPOSURE_COMPOSITE
    const float4 state = ResolvedExposure.Load(int3(0,0,0));
    // No readable scene samples or invalid metering: do not touch the output.
    if (!all(isfinite(state)) || state.w <= 0.0 || abs(state.x)>12.0) discard;
    const float gain = exp2(state.x);
    // Compare before multiplication so even a finite FLT_MAX highlight cannot overflow.
    const float scaledPeak = peak >= 4.0/gain ? 4.0 : peak*gain;
#endif
    // Scale very bright finite inputs first: reciprocal(FLT_MAX) may flush to zero.
    const float coarseScale = peak>1.0e20 ? 1.0e-20 : 1.0;
    precise float3 coarseRgb = v.rgb*coarseScale;
    precise float coarsePeak = peak*coarseScale;
#ifdef GGE_AUTO_EXPOSURE_COMPOSITE
    const float3 display = scaledPeak <= 0.25 ? v.rgb * gain : (coarseRgb/coarsePeak)*neutralPeak(scaledPeak);
#else
    const float3 display = peak <= 0.25 ? v.rgb : (coarseRgb/coarsePeak)*neutralPeak(peak);
#endif
    // A direct half-code (e.g. alpha=0.5) can be quantized differently by real RTV backends.
    // Choose the 8-bit alpha once, nearest-even; the RTV receives a representable code.
    const float alpha8 = round(v.a * 255.0) / 255.0;
    return float4(srgb(display.r), srgb(display.g), srgb(display.b), alpha8);
}
