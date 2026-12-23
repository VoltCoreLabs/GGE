// Original GGE scene fixture (MIT). Shared declaration fixes VS->PS register order.
struct SceneVertex
{
    float4 position    : SV_Position;
    float3 worldNormal : NORMAL0;
    float4 color       : COLOR0;
};
