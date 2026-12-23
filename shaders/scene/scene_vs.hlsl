// Original GGE synthetic D3D11 geometry scene (MIT).
#include "scene_interface.hlsli"

struct VertexInput
{
    float3 worldPosition : POSITION0;
    float3 worldNormal   : NORMAL0;
    float4 color         : COLOR0;
};

cbuffer SceneFrame : register(b0)
{
    row_major float4x4 CurrentVP;
    row_major float4x4 PreviousVP; // Reserved for a future motion output.
    float4 Controls;               // x=history valid, unused by color/depth tier.
};

SceneVertex VSMain(VertexInput input)
{
    SceneVertex output;
    output.position = mul(float4(input.worldPosition, 1.0), CurrentVP);
    output.worldNormal = input.worldNormal;
    output.color = input.color;
    return output;
}
