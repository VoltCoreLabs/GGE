// Original GGE synthetic world-normal / camera-motion fixture (MIT).
cbuffer SceneFrame : register(b0)
{
    row_major float4x4 CurrentVP;
    row_major float4x4 PreviousVP;
    float4 Controls; // valid generation, exact width, exact height, NDC depth rejection threshold
};

struct SurfaceVertex
{
    float4 rasterPosition : SV_Position;
    float3 worldNormal    : NORMAL0;
    float4 currentClip    : TEXCOORD0;
    float4 previousClip   : TEXCOORD1;
};

struct SurfaceOutput
{
    float4 normalAndValid : SV_Target0;
    float4 motionAndState : SV_Target1;
};
