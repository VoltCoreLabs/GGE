// Original GGE, MIT. Explicit mild owned display-linear lens finish.
// No scene inference, transfer, true calibrated optics or game/HUD authority.
cbuffer LensOptics : register(b0)
{
    float4 Strengths; // vignette, lateral dispersion px at corner, reserved zero
    uint4 Extent; // width, height, reserved zero
};
Texture2D<float4> DisplayLinear : register(t0);
RWTexture2D<float4> LensLinear : register(u0);

bool rawRange(float v,float cap)
{
    uint b=asuint(v),m=b&0x7fffffffu;
    return ((b&0x80000000u)==0u||m==0u)&&m<=asuint(cap);
}
bool normalOrZero(float v)
{
    uint m=asuint(v)&0x7fffffffu;
    return m==0u||m>=0x00800000u;
}
bool validColor(float4 c)
{
    return rawRange(c.x,1.f)&&rawRange(c.y,1.f)&&rawRange(c.z,1.f)&&rawRange(c.w,1.f);
}
bool validControls()
{
    return rawRange(Strengths.x,.4f)&&normalOrZero(Strengths.x)&&rawRange(Strengths.y,2.f)&&normalOrZero(Strengths.y)
        &&all(asuint(Strengths.zw)==0u)&&all(Extent.zw==0u);
}
struct Footprint
{
    float delta;
    float total;
    float lo;
    float hi;
    uint first;
    bool same;
};
bool gatherTap(int2 p,float weight,bool red,uint centerAlpha,float center,inout Footprint f)
{
    // An exactly zero weight does not access the neighbor or require a
    // texel beyond the boundary. All positive-weight texels must exist.
    if(weight==0.f)return true;
    if(weight<0.f||weight>1.f||any(p<0)||any(p>=int2(Extent.xy)))return false;
    float4 c=DisplayLinear.Load(int3(p,0));
    if(!validColor(c)||asuint(c.a)!=centerAlpha)return false;
    float value=red?c.r:c.b;
    uint bits=asuint(value);
    if(f.total==0.f)f.first=bits;
    else if(bits!=f.first)f.same=false;
    precise float difference=value-center;
    f.delta+=weight*difference;
    f.total+=weight;
    f.lo=min(f.lo,value);f.hi=max(f.hi,value);
    return true;
}
bool filterLane(float2 pos,bool red,uint alpha,uint centerBits,out uint filtered)
{
    filtered=centerBits;
    if(any((asuint(pos)&0x7f800000u)==0x7f800000u)||any(pos<0.f)||any(pos>float2(Extent.xy-1u)))return false;
    float2 lower=floor(pos);
    int2 base=int2(lower);
    precise float2 fraction=pos-lower;
    float2 inv=1.f-fraction;
    float center=asfloat(centerBits);
    Footprint f;f.delta=0.f;f.total=0.f;f.lo=1.f;f.hi=0.f;f.first=0u;f.same=true;
    if(!gatherTap(base,inv.x*inv.y,red,alpha,center,f))return false;
    if(!gatherTap(base+int2(1,0),fraction.x*inv.y,red,alpha,center,f))return false;
    if(!gatherTap(base+int2(0,1),inv.x*fraction.y,red,alpha,center,f))return false;
    if(!gatherTap(base+int2(1,1),fraction.x*fraction.y,red,alpha,center,f))return false;
    if(f.total<=0.f)return false;
    if(f.same)
    {
        if(f.first==centerBits||((f.first&0x7fffffffu)<0x00800000u&&(centerBits&0x7fffffffu)<0x00800000u)||asfloat(f.first)==center)return true;
        filtered=f.first;return true;
    }
    // A difference form and common positive weight normalization preserve
    // the constant field; clamp only to actual admitted channel extrema.
    precise float adjustment=f.delta/f.total;
    if((asuint(adjustment)&0x7fffffffu)<0x00800000u)return true;
    precise float v=clamp(center+adjustment,f.lo,f.hi);
    if(!rawRange(v,1.f))return false;
    if(v!=center)filtered=asuint(v);
    return true;
}
uint attenuate(uint bits,float gain)
{
    uint magnitude=bits&0x7fffffffu;
    // Do not lose valid tiny metadata through binary32 FTZ at a dark corner.
    if(magnitude<0x00800000u||gain>=1.f)return bits;
    precise float v=asfloat(bits)*gain;
    uint result=asuint(v);
    if(result<0x00800000u||result>=magnitude)return bits;
    return result;
}
[numthreads(8,8,1)]
void CSOwnedLensOptics(uint3 id:SV_DispatchThreadID)
{
    uint2 size=Extent.xy;
    if(any(size<1u)||any(size>4096u)||size.x*size.y>262144u||any(id.xy>=size))return;
    uint w,h;
    DisplayLinear.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    LensLinear.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 center=DisplayLinear.Load(int3(id.xy,0));
    uint4 raw=asuint(center);
    LensLinear[id.xy]=asfloat(raw);
    if(!validColor(center)||!validControls())return;
    // Pixel-space sensor diagonal, rather than a stretched UV circle.
    precise float2 halfExtent=.5f*float2(size);
    precise float2 sensor=float2(id.xy)+.5f-halfExtent;
    precise float diagonal=sqrt(dot(halfExtent,halfExtent));
    precise float2 q=sensor/diagonal;
    precise float radius2=saturate(dot(q,q));
    if(radius2<=0.f)return;
    uint r=raw.r,b=raw.b;
    if(Strengths.y>0.f)
    {
        precise float2 offset=q*(Strengths.y*radius2);
        uint red,blue;
        // Treat the paired optical footprint as a unit: an unknown edge or
        // alpha discontinuity never produces a one-sided chromatic shift.
        bool validRed=filterLane(float2(id.xy)+offset,true,raw.a,raw.r,red);
        bool validBlue=filterLane(float2(id.xy)-offset,false,raw.a,raw.b,blue);
        if(validRed&&validBlue){r=red;b=blue;}
    }
    precise float denominator=1.f+radius2;
    precise float cos4=1.f/(denominator*denominator);
    precise float gain=clamp(1.f-Strengths.x*(1.f-cos4),.7f,1.f);
    LensLinear[id.xy]=asfloat(uint4(attenuate(r,gain),attenuate(raw.g,gain),attenuate(b,gain),raw.a));
}
