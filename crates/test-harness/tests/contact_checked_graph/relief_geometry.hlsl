// Original GGE test-only actual owned material chart geometry. The native
// D32 remains the base floor/wall plane, not displaced by the height atlas.
cbuffer OwnedGeometry : register(b0) { uint4 ExtentVariant; };
struct Geometry
{
    float4 normal:SV_Target0;
    float4 receiver:SV_Target1;
    float4 tangent:SV_Target2;
    float4 chart:SV_Target3;
    float depth:SV_Depth;
};
Geometry PSOwnedReliefGeometry(float4 position:SV_Position)
{
    Geometry o;
    precise float y=(1.f-2.f*position.y/float(ExtentVariant.y))*.7f;
    bool floorSurface=y<0.f&&-1.2f/y<6.f;
    float z=floorSurface?-1.2f/y:6.f;
    o.depth=(1.f-.1f/z)/(1.f-.1f/40.f);
    o.normal=floorSurface?float4(0,1,0,1):float4(0,0,-1,1);
    uint x=uint(position.x);
    // Some real wall receivers are explicitly classified but face away
    // from the chosen light. The rest are not relief receivers.
    bool receives=floorSurface||(x>=10u&&x<15u);
    o.receiver=float4(receives?1.f:0.f,0,1,0);
    o.tangent=float4(1,0,0,1); // known U; V=right-handed cross(N,T)
    precise float wx=(2.f*position.x/float(ExtentVariant.x)-1.f)*.9f*z;
    precise float wy=y*z;
    precise float u=(wx+3.2f)/.05f;
    precise float v=(floorSurface?6.4f-z:3.2f-wy)/.05f;
    o.chart=0.f;
    if(receives&&u>=0.f&&u<128.f&&v>=0.f&&v<128.f)
    {
        // Exact per-pixel, noninterpolated authored region from the same
        // physical chart mapping as the separate native height atlas.
        uint2 cell=uint2(float2(u,v));
        uint region=1u+cell.x/16u+8u*(cell.y/16u);
        o.chart=float4(u,v,float(region),1.f);
        if(floorSurface&&x==3u)o.chart.z+=.5f; // malformed explicit region
        if(floorSurface&&x==4u)o.tangent=float4(0,1,0,1); // invalid tangent
    }
    if(x==2u&&position.y<1.f)o.depth=1.f; // explicit invalid clear receiver
    return o;
}
