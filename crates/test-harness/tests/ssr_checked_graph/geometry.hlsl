// Original GGE test-only analytic owned scene. Fullscreen floor/wall chart,
// exact forward D32 and current explicit world-normal/motion/material MRT.
cbuffer OwnedGeometry : register(b0) { uint4 ExtentVariant; };
struct Geometry { float4 normal:SV_Target0; float4 motion:SV_Target1;
                  float4 material:SV_Target2; float depth:SV_Depth; };
Geometry PSOwnedGeometry(float4 position:SV_Position)
{
    Geometry o;
    precise float y=(1.f-2.f*position.y/float(ExtentVariant.y))*.7f;
    bool floorSurface=y<0.f&&-1.2f/y<6.f;
    float z=floorSurface?-1.2f/y:6.f;
    o.depth=(1.f-.1f/z)/(1.f-.1f/40.f);
    o.normal=floorSurface?float4(0,1,0,1):float4(0,0,-1,1);
    o.material=floorSurface?float4(.2f,.6f,1,0):float4(.95f,0,1,0);
    uint x=uint(position.x);
    bool valid=ExtentVariant.z==0u||(floorSurface?x<16u:x>=16u);
    o.motion=valid?float4(0,0,1,4):0.f;
    return o;
}
