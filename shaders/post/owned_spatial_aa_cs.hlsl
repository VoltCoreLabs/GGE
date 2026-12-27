// Conservative spatial smoothing of qualified oblique luminance edges on
// known owned display-linear Rec709 before any transfer/HUD. No history,
// jitter, motion, game inference or FXAA/TAA equivalence.
cbuffer SpatialAaConstants : register(b0)
{
    float4 ThresholdStrengthReserved;
    uint4 ExtentReserved;
};
Texture2D<float4> DisplayLinear : register(t0);
RWTexture2D<float4> SmoothedLinear : register(u0);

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
    return dot(p.rgb,float3(.2126f,.7152f,.0722f));
}
uint4 filteredPixel(uint2 pixel,uint2 size)
{
    int2 q=int2(pixel);
    float4 center=DisplayLinear.Load(int3(q,0));
    uint4 raw=asuint(center);
    // Always retain the original at borders: no guessed/clamped off-image
    // support, no partial neighborhood, or malformed center.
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

    // Sobel luma orientation plus actual axial bracketing excludes straight
    // axes, flat regions, isolated peaks and unsupported corner-only evidence.
    float gx=(yne+2.f*ye+yse)-(ynw+2.f*yw+ysw);
    float gy=(ysw+2.f*ys+yse)-(ynw+2.f*yn+yne);
    float ax=abs(gx), ay=abs(gy);
    float small=min(ax,ay), large=max(ax,ay);
    float dx=ye-yw, dy=ys-yn;
    float axialLo=min(min(yw,ye),min(yn,ys));
    float axialHi=max(max(yw,ye),max(yn,ys));
    if (small<=0.f || 4.f*small<large
        || abs(dx)<.5f*threshold || abs(dy)<.5f*threshold
        || gx*dx<=0.f || gy*dy<=0.f || yc<axialLo || yc>axialHi) return raw;

    float sum=ax+ay;
    float confidence=saturate(2.f*small/sum);
    float gate=saturate((contrast-threshold)/threshold);
    float amount=ThresholdStrengthReserved.y*confidence*gate;
    float3 pairX=(west.rgb+east.rgb)*.5f;
    float3 pairY=(n.rgb+s.rgb)*.5f;
    float3 crossNormal=clamp((ax*pairX+ay*pairY)/sum,0.f,1.f);
    float3 delta=amount*(crossNormal-center.rgb);
    // Keep untouched lanes and straight alpha raw. Canonical SM5 tiny
    // changes are no-op, not a reason to perform +0 on the original.
    uint4 result=raw;
    [unroll] for (uint channel=0u;channel<3u;++channel) {
        uint magnitude=asuint(delta[channel]) & 0x7fffffffu;
        if (magnitude>=0x00800000u && magnitude<=asuint(.5f))
            result[channel]=asuint(saturate(asfloat(raw[channel])+delta[channel]));
    }
    return result;
}

[numthreads(8,8,1)]
void CSOwnedSpatialAa(uint3 id : SV_DispatchThreadID)
{
    uint w,h,ow,oh;
    DisplayLinear.GetDimensions(w,h);
    SmoothedLinear.GetDimensions(ow,oh);
    if (!validControls() || any(uint2(w,h)!=ExtentReserved.xy)
        || w!=ow || h!=oh || id.x>=w || id.y>=h) return;

    SmoothedLinear[id.xy]=asfloat(filteredPixel(id.xy,uint2(w,h)));
}
