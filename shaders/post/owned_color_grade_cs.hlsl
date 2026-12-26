// Explicit owned display-linear color only: no exposure, tone map, transfer or HUD.
// Fixed full-overwrite SM5 recipe. Alpha is straight metadata, never graded.
cbuffer GradeConstants : register(b0)
{
    float4 GainsSaturation; // RGB gains, saturation
    float4 ContrastReserved; // contrast, reserved zero
    uint4 ExtentReserved; // width, height, reserved zero
};
Texture2D<float4> DisplayLinear : register(t0);
RWTexture2D<float4> GradedLinear : register(u0);

bool rawInRange(float x, float lo, float hi)
{
    uint bits=asuint(x), magnitude=bits & 0x7fffffffu;
    return ((bits & 0x80000000u)==0u || magnitude==0u)
        && magnitude>=asuint(lo) && magnitude<=asuint(hi);
}
bool validSource(float4 p)
{
    return rawInRange(p.x,0.f,1.f) && rawInRange(p.y,0.f,1.f)
        && rawInRange(p.z,0.f,1.f) && rawInRange(p.w,0.f,1.f);
}
bool validControls()
{
    uint satBits=asuint(GainsSaturation.w) & 0x7fffffffu;
    return rawInRange(GainsSaturation.x,.5f,2.f)
        && rawInRange(GainsSaturation.y,.5f,2.f)
        && rawInRange(GainsSaturation.z,.5f,2.f)
        && rawInRange(GainsSaturation.w,0.f,2.f)
        && (satBits==0u || satBits>=0x00800000u)
        && rawInRange(ContrastReserved.x,.5f,1.5f)
        && all((asuint(ContrastReserved.yzw) & 0x7fffffffu)==0u)
        && all(ExtentReserved.zw==0u);
}
float fitChannel(float delta, float luminance)
{
    // Divide only when the channel would otherwise exceed the gamut.
    if (delta>1.f-luminance) return (1.f-luminance)/delta;
    if (delta< -luminance) return luminance/(-delta);
    return 1.f;
}
[numthreads(8,8,1)]
void CSOwnedColorGrade(uint3 id : SV_DispatchThreadID)
{
    uint w,h,ow,oh;
    DisplayLinear.GetDimensions(w,h);
    GradedLinear.GetDimensions(ow,oh);
    if (any(uint2(w,h)!=ExtentReserved.xy) || ow!=w || oh!=h
        || id.x>=w || id.y>=h) return;
    float4 original=DisplayLinear.Load(int3(id.xy,0));
    if (!validControls() || !validSource(original)
        || (all(GainsSaturation==1.f) && ContrastReserved.x==1.f)) {
        GradedLinear[id.xy]=original;
        return;
    }

    // Uniform peak compression preserves RGB ratios at gain overflow.
    float3 balanced=original.rgb*GainsSaturation.rgb;
    balanced/=max(1.f,max(balanced.r,max(balanced.g,balanced.b)));
    float y=saturate(dot(balanced,float3(.2126f,.7152f,.0722f)));
    // Monotone cubic contrast curve on the bounded declared range [.5,1.5].
    // Black, white and midpoint anchors are unchanged; no hard contrast clip.
    float luminance=saturate(y+2.f*(ContrastReserved.x-1.f)*y*(1.f-y)*(2.f*y-1.f));
    float3 chroma=(balanced-y)*GainsSaturation.w;
    // One chroma scale, shared by all channels, avoids independent hue clipping.
    float scale=min(fitChannel(chroma.x,luminance),
                    min(fitChannel(chroma.y,luminance),fitChannel(chroma.z,luminance)));
    GradedLinear[id.xy]=float4(saturate(luminance+scale*chroma),original.a);
}
