// Additive owned HDR -> display-linear Rec709 only. Original neutral shoulder
// and actual current Auto meter semantics, NO sRGB transfer or alpha quantize.
// Full overwrite: invalid source/meter produces explicit negative-alpha
// sentinel, never retained bytes or a valid display claim.
Texture2D<float4> SceneLinear : register(t0);
Texture2D<float4> ResolvedExposure : register(t1);
bool rawFinite(float x)
{
    return (asuint(x)&0x7f800000u)!=0x7f800000u;
}
bool rawNonnegativeFinite(float x)
{
    uint bits=asuint(x), magnitude=bits&0x7fffffffu;
    return rawFinite(x) && ((bits&0x80000000u)==0u || magnitude==0u);
}
bool validHdr(float4 p)
{
    return rawNonnegativeFinite(p.x) && rawNonnegativeFinite(p.y)
        && rawNonnegativeFinite(p.z) && rawNonnegativeFinite(p.a)
        && (asuint(p.a)&0x7fffffffu)<=asuint(1.f);
}
float4 invalidLinear()
{
    return float4(0.f,0.f,0.f,-1.f);
}
float neutralPeak(float x)
{
    // Same original identity/derivative at .25 and white/zero slope at 4.
    if (x<=.25f) return x;
    if (x>=4.f) return 1.f;
    float t=(4.f-x)/3.75f;
    float t2=t*t;
    return 1.f-.75f*t2*t2*t;
}
float4 tone(float4 hdr,float gain)
{
    if (!validHdr(hdr)) return invalidLinear();
    float peak=max(hdr.r,max(hdr.g,hdr.b));
    // Compare before multiplication and scale very bright RGB first, as the
    // old owned preview does. No overflow/reciprocal FLT_MAX underflow.
    float scaledPeak=peak>=4.f/gain ? 4.f : peak*gain;
    float coarseScale=peak>1.0e20f ? 1.0e-20f : 1.f;
    precise float3 coarseRgb=hdr.rgb*coarseScale;
    precise float coarsePeak=peak*coarseScale;
    float3 display;
    if (scaledPeak<=.25f) display=hdr.rgb*gain;
    else display=(coarseRgb/coarsePeak)*neutralPeak(scaledPeak);
    uint4 result=asuint(float4(saturate(display),0.f));
    result.w=asuint(hdr.a);
    return asfloat(result);
}
bool validMeter(float4 m,uint population)
{
    return rawFinite(m.x) && rawFinite(m.y) && rawFinite(m.z)
        && rawNonnegativeFinite(m.w)
        && all(abs(m.xyz)<=12.f) && m.w>0.f && m.w<=float(population)
        && m.w==floor(m.w);
}
float4 PSToneLinearNeutral(float4 screen : SV_Position) : SV_Target0
{
    uint w,h;
    SceneLinear.GetDimensions(w,h);
    uint2 p=uint2(screen.xy);
    if(w==0u || h==0u || w>4096u || h>4096u || w*h>262144u || any(p>=uint2(w,h)))return invalidLinear();
    return tone(SceneLinear.Load(int3(p,0)),1.f);
}
float4 PSToneLinearAuto(float4 screen : SV_Position) : SV_Target0
{
    uint w,h,mw,mh;
    SceneLinear.GetDimensions(w,h);
    ResolvedExposure.GetDimensions(mw,mh);
    uint2 p=uint2(screen.xy);
    if(w==0u || h==0u || w>4096u || h>4096u || w*h>262144u
       || any(p>=uint2(w,h)) || mw!=1u || mh!=1u)return invalidLinear();
    float4 meter=ResolvedExposure.Load(int3(0,0,0));
    if(!validMeter(meter,w*h))return invalidLinear();
    return tone(SceneLinear.Load(int3(p,0)),exp2(meter.x));
}
