// Original GGE test-only explicit floor/wall/sky aperture and independent
// reflection material + diffuse albedo. One real current D32 and normal/motion.
// The known authored source is not inferred from game resources or scene color.
cbuffer OwnedGeometry : register(b0) { uint4 ExtentVariant; };
struct Geometry {
    float4 normal:SV_Target0;
    float4 motion:SV_Target1;
    float4 material:SV_Target2;
    float4 albedo:SV_Target3;
    float depth:SV_Depth;
};
Geometry PSOwnedGeometry(float4 position:SV_Position)
{
    Geometry o;
    precise float y=(1.f-2.f*position.y/float(ExtentVariant.y))*.7f;
    bool floorSurface=y<0.f&&-1.2f/y<6.f;
    uint2 px=uint2(position.xy);
    bool sky=!floorSurface&&(px.y<8u||(px.x>=10u&&px.x<=22u&&px.y<14u));
    if(sky){o.normal=0.f;o.motion=0.f;o.material=0.f;o.albedo=0.f;o.depth=1.f;return o;}
    float z=floorSurface?-1.2f/y:6.f;
    o.depth=(1.f-.1f/z)/(1.f-.1f/40.f);
    o.normal=floorSurface?float4(0,1,0,1):float4(0,0,-1,1);
    o.material=floorSurface?float4(.2f,.6f,1,0):float4(.95f,0,1,0);
    o.albedo=floorSurface?float4(.5f,.625f,.75f,1):float4(.625f,.5f,.375f,1);
    bool valid=ExtentVariant.z==0u||px.x<16u;
    o.motion=valid?float4(0,0,1,4):0.f;
    return o;
}
