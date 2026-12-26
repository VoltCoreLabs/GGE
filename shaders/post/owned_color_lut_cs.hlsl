// Explicit owned display-linear Rec709 only. Separate fixed current LUT atlas;
// no transfer, exposure, tone map, LUT-space inference or implicit sampler.
Texture2D<float4> DisplayLinear : register(t0);
Texture2D<float4> LutAtlas : register(t1);
RWTexture2D<float4> LutLinear : register(u0);

bool unitValue(float x)
{
    uint bits=asuint(x), magnitude=bits & 0x7fffffffu;
    return ((bits & 0x80000000u)==0u || magnitude==0u)
        && magnitude<=asuint(1.f);
}
bool validSource(float4 p)
{
    return unitValue(p.x) && unitValue(p.y) && unitValue(p.z) && unitValue(p.w);
}
float3 lutNode(uint3 rgbIndex, uint n)
{
    // Red fastest, green next, blue layer. No neighboring atlas rows are
    // sampled implicitly, and all eight indices are inside the actual grid.
    return LutAtlas.Load(int3(rgbIndex.x+n*rgbIndex.y,rgbIndex.z,0)).rgb;
}
[numthreads(8,8,1)]
void CSOwnedColorLut(uint3 id : SV_DispatchThreadID)
{
    uint w,h,ow,oh,aw,n;
    DisplayLinear.GetDimensions(w,h);
    LutLinear.GetDimensions(ow,oh);
    LutAtlas.GetDimensions(aw,n);
    if (ow!=w || oh!=h || n<2u || n>33u || aw!=n*n
        || id.x>=w || id.y>=h) return;
    float4 original=DisplayLinear.Load(int3(id.xy,0));
    if (!validSource(original)) {
        LutLinear[id.xy]=original;
        return;
    }
    float3 coordinates=original.rgb*float(n-1u);
    uint3 lo=min(uint3(coordinates),n-2u);
    float3 f=saturate(coordinates-float3(lo));
    // Trilinear interpolation, explicit R->G->B. The immutable atlas contains
    // only validated finite unit RGB; a final saturation protects FP rounding.
    float3 z0y0=lerp(lutNode(lo,n),lutNode(lo+uint3(1,0,0),n),f.x);
    float3 z0y1=lerp(lutNode(lo+uint3(0,1,0),n),lutNode(lo+uint3(1,1,0),n),f.x);
    float3 z1y0=lerp(lutNode(lo+uint3(0,0,1),n),lutNode(lo+uint3(1,0,1),n),f.x);
    float3 z1y1=lerp(lutNode(lo+uint3(0,1,1),n),lutNode(lo+uint3(1,1,1),n),f.x);
    float3 color=lerp(lerp(z0y0,z0y1,f.y),lerp(z1y0,z1y1,f.y),f.z);
    LutLinear[id.xy]=float4(saturate(color),original.a);
}
