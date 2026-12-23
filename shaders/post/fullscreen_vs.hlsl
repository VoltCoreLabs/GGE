// Original GGE reference pass (MIT). Draw(3, 0), TRIANGLELIST, no vertex buffer.
float4 VSMain(uint id : SV_VertexID) : SV_Position
{
    const float2 corner = float2((id << 1u) & 2u, id & 2u);
    return float4(corner * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
}
