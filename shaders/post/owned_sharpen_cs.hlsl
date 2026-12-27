// Explicit conservative local luma high-pass in owned display-linear Rec709
// before any transfer/HUD. No detail synthesis, CAS-copy, game or temporal.
cbuffer SharpenConstants : register(b0)
{
    float4 ThresholdStrengthReserved;
    uint4 ExtentReserved;
};
Texture2D<float4> DisplayLinear : register(t0);
RWTexture2D<float4> SharpenedLinear : register(u0);

bool rawRange(float x, float lo, float hi)
{
    uint bits=asuint(x), magnitude=bits & 0x7fffffffu;
    return ((bits & 0x80000000u)==0u || magnitude==0u)
        && magnitude>=asuint(lo) && magnitude<=asuint(hi);
}
bool validSource(float4 p)
{
    return rawRange(p.x,0.f,1.f) && rawRange(p.y,0.f,1.f)
        && rawRange(p.z,0.f,1.f) && rawRange(p.w,0.f,1.f);
}
bool validControls()
{
    float4 p=ThresholdStrengthReserved;
    uint2 size=ExtentReserved.xy;
    return rawRange(p.x,1.f/256.f,.5f) && rawRange(p.y,asfloat(0x00800000u),.5f)
        && all(asuint(p.zw)==0u) && all(ExtentReserved.zw==0u)
        && all(size>=3u) && all(size<=4096u) && size.x*size.y<=262144u;
}
float luminance(float4 p)
{
    return saturate(dot(p.rgb,float3(.2126f,.7152f,.0722f)));
}
uint4 sharpenPixel(uint2 pixel,uint2 size)
{
    int2 q=int2(pixel);
    float4 center=DisplayLinear.Load(int3(q,0));
    uint4 raw=asuint(center);
    // No invented off-image support or incomplete/malformed neighborhood.
    if (pixel.x==0u || pixel.y==0u || pixel.x==size.x-1u || pixel.y==size.y-1u || !validSource(center)) return raw;
    float4 nw=DisplayLinear.Load(int3(q+int2(-1,-1),0));
    float4 n=DisplayLinear.Load(int3(q+int2(0,-1),0));
    float4 ne=DisplayLinear.Load(int3(q+int2(1,-1),0));
    float4 west=DisplayLinear.Load(int3(q+int2(-1,0),0));
    float4 east=DisplayLinear.Load(int3(q+int2(1,0),0));
    float4 sw=DisplayLinear.Load(int3(q+int2(-1,1),0));
    float4 s=DisplayLinear.Load(int3(q+int2(0,1),0));
    float4 se=DisplayLinear.Load(int3(q+int2(1,1),0));
    if (!validSource(nw) || !validSource(n) || !validSource(ne)
        || !validSource(west) || !validSource(east)
        || !validSource(sw) || !validSource(s) || !validSource(se)) return raw;

    float ynw=luminance(nw), yn=luminance(n), yne=luminance(ne);
    float yw=luminance(west), yc=luminance(center), ye=luminance(east);
    float ysw=luminance(sw), ys=luminance(s), yse=luminance(se);
    float lo=min(min(min(ynw,yn),min(yne,yw)),min(min(yc,ye),min(ysw,min(ys,yse))));
    float hi=max(max(max(ynw,yn),max(yne,yw)),max(max(yc,ye),max(ysw,max(ys,yse))));
    float contrast=hi-lo;
    float threshold=ThresholdStrengthReserved.x;
    if (contrast<=threshold) return raw;

    // Normalized separable [1 2 1]×[1 2 1] low-pass. Do not manufacture
    // midtone contrast by unbounded amplification of a local extremum.
    float lowpass=saturate(((ynw+2.f*yn+yne)+2.f*(yw+2.f*yc+ye)+(ysw+2.f*ys+yse))/16.f);
    float gate=saturate((contrast-threshold)/threshold);
    float requested=ThresholdStrengthReserved.y*gate*(yc-lowpass);

    // One neutral RGB offset preserves chroma differences in the exact
    // arithmetic. Bound it by local luma extrema, a contrast eighth and
    // actual RGB cube headroom; hard steps/local extrema cannot overshoot.
    float limit=contrast*.125f;
    float lower=max(max(lo-yc,-limit),-min(center.r,min(center.g,center.b)));
    float upper=min(min(hi-yc,limit),1.f-max(center.r,max(center.g,center.b)));
    float delta=clamp(requested,lower,upper);
    uint magnitude=asuint(delta)&0x7fffffffu;
    if (magnitude<0x00800000u || magnitude>asuint(.125f)) return raw;

    uint4 result=raw;
    result.rgb=asuint(saturate(asfloat(raw.rgb)+delta));
    return result;
}
[numthreads(8,8,1)]
void CSOwnedSharpen(uint3 id : SV_DispatchThreadID)
{
    uint w,h,ow,oh;
    DisplayLinear.GetDimensions(w,h);
    SharpenedLinear.GetDimensions(ow,oh);
    if (!validControls() || any(uint2(w,h)!=ExtentReserved.xy)
        || w!=ow || h!=oh || id.x>=w || id.y>=h) return;
    SharpenedLinear[id.xy]=asfloat(sharpenPixel(id.xy,uint2(w,h)));
}
