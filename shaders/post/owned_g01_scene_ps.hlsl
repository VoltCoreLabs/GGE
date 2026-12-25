// Original GGE, MIT. Owned synthetic HDR motion/lighting chart, NOT a GTA scene adapter.
// Real fullscreen GPU producer. Every channel is scene-linear Rec.709, alpha straight.
cbuffer SyntheticFrame : register(b0)
{
    uint4 ExtentMotion; // width, height, world strip shift, reserved zero
    float4 Lighting;   // bounded intensity, reserved zeros
};
float4 PSOwnedG01Scene(float4 screen : SV_Position) : SV_Target0
{
    uint2 p=uint2(screen.xy);
    if(any(ExtentMotion.xy==0u)||any(ExtentMotion.xy>4096u)||any(p>=ExtentMotion.xy)||
       ExtentMotion.z>=8u||ExtentMotion.w!=0u||!all(isfinite(Lighting))||
       Lighting.x<0.015625f||Lighting.x>64.f||any(Lighting.yzw!=0.f)) discard;
    uint lane=(p.x+ExtentMotion.z)%8u;
    // Dyadic original radiances make a deterministic spatial fixture with dark wall,
    // colored materials, bright window, black, and a high-energy highlight.
    float3 c;
    switch(lane)
    {
    case 0u: c=float3(.015625f,.03125f,.0625f); break;
    case 1u: c=float3(.03125f,.015625f,.0078125f); break;
    case 2u: c=float3(.125f,.25f,.5f); break;
    case 3u: c=float3(1.5f,.5f,.25f); break;
    case 4u: c=float3(8.f,4.f,2.f); break;
    case 5u: c=float3(0.f,0.f,0.f); break;
    case 6u: c=float3(.5f,.75f,.25f); break;
    default: c=float3(16.f,8.f,4.f); break;
    }
    const uint row=p.y%3u;
    const float rowFactor=row==0u ? 1.f : (row==1u ? .5f : .25f);
    const uint alphaPattern=(p.x+2u*p.y)%5u;
    const float alpha=alphaPattern==0u ? 0.f : (alphaPattern==1u ? .5f : 1.f);
    return float4(c*rowFactor*Lighting.x,alpha);
}
