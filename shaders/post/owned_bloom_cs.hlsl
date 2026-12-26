// Explicit owned pre-tone-map scene-linear HDR. No exposure, transfer,
// tone mapping, display/HUD or inferred game source. Full valid output,
// private exact current controls and actual four-pass graph lineage.
cbuffer BloomConstants : register(b0)
{
    float4 ThresholdKneeStrengthReserved;
    uint4 FullExtentRadiusReserved;
};
Texture2D<float4> Input0 : register(t0);
Texture2D<float4> Input1 : register(t1);
RWTexture2D<float4> Output0 : register(u0);

bool rawRange(float x, float lo, float hi)
{
    uint bits=asuint(x), magnitude=bits & 0x7fffffffu;
    return ((bits & 0x80000000u)==0u || magnitude==0u)
        && magnitude>=asuint(lo) && magnitude<=asuint(hi);
}
bool validControls()
{
    float4 p=ThresholdKneeStrengthReserved;
    uint k=asuint(p.y) & 0x7fffffffu;
    uint2 fullSize=FullExtentRadiusReserved.xy;
    return rawRange(p.x,.25f,16.f) && rawRange(p.y,0.f,p.x)
        && (k==0u || k>=asuint(1.f/256.f))
        && rawRange(p.z,asfloat(0x00800000u),.5f) && asuint(p.w)==0u
        && all(fullSize>0u) && all(fullSize<=4096u)
        && fullSize.x*fullSize.y<=262144u
        && FullExtentRadiusReserved.z>=1u && FullExtentRadiusReserved.z<=3u
        && FullExtentRadiusReserved.w==0u;
}
bool validRgb(float3 rgb)
{
    return rawRange(rgb.x,0.f,64.f) && rawRange(rgb.y,0.f,64.f)
        && rawRange(rgb.z,0.f,64.f);
}
bool validSource(float4 p)
{
    return validRgb(p.rgb) && rawRange(p.a,0.f,1.f);
}
bool validLayer(float4 p)
{
    return validRgb(p.rgb) && asuint(p.a)==0u;
}
uint2 halfSize()
{
    return (FullExtentRadiusReserved.xy+1u)/2u;
}
bool exactExtents(uint2 inSize, uint2 outSize)
{
    uint iw,ih,ow,oh;
    Input0.GetDimensions(iw,ih);
    Output0.GetDimensions(ow,oh);
    return all(uint2(iw,ih)==inSize) && all(uint2(ow,oh)==outSize);
}
float3 bright(float4 original)
{
    if (!validSource(original)) return 0.f;
    float y=dot(original.rgb,float3(.2126f,.7152f,.0722f));
    float threshold=ThresholdKneeStrengthReserved.x;
    float knee=ThresholdKneeStrengthReserved.y;
    float excess=max(0.f,y-threshold);
    // Quadratic soft band from threshold-knee to threshold+knee, joined
    // continuously to the hard excess at threshold+knee. Hue ratios remain.
    if (knee>0.f) {
        float s=clamp(y-threshold+knee,0.f,2.f*knee);
        excess=max(excess,(s*s)/(4.f*knee));
    }
    if (y<=0.f || excess<=0.f) return 0.f;
    return original.rgb*min(excess/y,1.f);
}
[numthreads(8,8,1)]
void CSBloomExtract(uint3 id : SV_DispatchThreadID)
{
    uint2 fullSize=FullExtentRadiusReserved.xy;
    uint2 halfExtent=halfSize();
    if (!validControls() || !exactExtents(fullSize,halfExtent)
        || any(id.xy>=halfExtent)) return;
    float3 sum=0.f;
    uint count=0u;
    [unroll] for (uint y=0u;y<2u;++y) {
        [unroll] for (uint x=0u;x<2u;++x) {
            uint2 q=id.xy*2u+uint2(x,y);
            if (all(q<fullSize)) {
                sum+=bright(Input0.Load(int3(q,0)));
                ++count;
            }
        }
    }
    // Count only existing full pixels (including invalid-as-zero) at odd
    // edges, never duplicate missing texels or amplify malformed sources.
    if (count==0u) return;
    Output0[id.xy]=float4(min(sum/float(count),64.f),0.f);
}
void blurAxis(uint3 id, int2 axis)
{
    uint2 extent=halfSize();
    if (!validControls() || !exactExtents(extent,extent)
        || any(id.xy>=extent)) return;
    int radius=int(FullExtentRadiusReserved.z);
    float3 sum=0.f;
    [unroll] for (int i=-3;i<=3;++i) {
        if (abs(i)<=radius) {
            int2 q=clamp(int2(id.xy)+i*axis,int2(0,0),int2(extent)-1);
            float4 p=Input0.Load(int3(q,0));
            if (validLayer(p)) sum+=p.rgb*float(radius+1-abs(i));
        }
    }
    // Separable normalized triangular weights, edge clamping; support is at
    // most seven samples per half-resolution pass.
    float norm=float((radius+1)*(radius+1));
    Output0[id.xy]=float4(min(sum/norm,64.f),0.f);
}
[numthreads(8,8,1)]
void CSBloomHorizontal(uint3 id : SV_DispatchThreadID)
{
    blurAxis(id,int2(1,0));
}
[numthreads(8,8,1)]
void CSBloomVertical(uint3 id : SV_DispatchThreadID)
{
    blurAxis(id,int2(0,1));
}
[numthreads(8,8,1)]
void CSBloomCompose(uint3 id : SV_DispatchThreadID)
{
    uint2 fullSize=FullExtentRadiusReserved.xy;
    uint2 extent=halfSize();
    uint bw,bh;
    Input1.GetDimensions(bw,bh);
    if (!validControls() || !exactExtents(fullSize,fullSize)
        || any(uint2(bw,bh)!=extent) || any(id.xy>=fullSize)) return;
    float4 original=Input0.Load(int3(id.xy,0));
    uint4 raw=asuint(original);
    if (!validSource(original)) {
        Output0[id.xy]=asfloat(raw);
        return;
    }
    // Center-aligned normalized mapping between the actual odd/full and
    // ceil-half extents. Explicit four loads and clamped edges, no sampler.
    float2 pos=clamp((float2(id.xy)+.5f)*float2(extent)/float2(fullSize)-.5f,
                     float2(0,0),float2(extent-1u));
    uint2 lo=uint2(pos);
    uint2 hi=min(lo+1u,extent-1u);
    float2 t=saturate(pos-float2(lo));
    float4 a=Input1.Load(int3(lo,0));
    float4 b=Input1.Load(int3(hi.x,lo.y,0));
    float4 c=Input1.Load(int3(lo.x,hi.y,0));
    float4 d=Input1.Load(int3(hi,0));
    if (!validLayer(a) || !validLayer(b) || !validLayer(c) || !validLayer(d)) {
        Output0[id.xy]=asfloat(raw);
        return;
    }
    float3 halo=clamp(lerp(lerp(a.rgb,b.rgb,t.x),lerp(c.rgb,d.rgb,t.x),t.y),0.f,64.f);
    float3 extra=halo*ThresholdKneeStrengthReserved.z;
    // Explicit raw preservation, including signed zero and subnormal
    // original lanes. Canonical SM5 tiny/zero addition does not authorize
    // any arithmetic on that lane; normal positive extras are bounded.
    uint4 result=raw;
    [unroll] for (uint channel=0u;channel<3u;++channel) {
        uint bits=asuint(extra[channel]);
        if (bits>=0x00800000u && bits<=asuint(32.f))
            result[channel]=asuint(min(asfloat(raw[channel])+extra[channel],64.f));
    }
    Output0[id.xy]=asfloat(result);
}
