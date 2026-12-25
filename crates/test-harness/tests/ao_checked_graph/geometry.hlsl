// Original GGE test-only deterministic owned analytic screen chart. Fullscreen
// producer writes actual D32 and matching world normal/motion MRT. The later
// moved/invalid-motion chart is an explicit rejection witness, not a game scene.
cbuffer GeometryFrame : register(b0) { uint4 ExtentVariant; };
struct GeometryOutput {
    float4 normal : SV_Target0;
    float4 motion : SV_Target1;
    float depth : SV_Depth;
};
GeometryOutput PSOwnedGeometry(float4 position : SV_Position) {
    uint2 p = uint2(position.xy);
    GeometryOutput o;
    bool sky = p.y < 3u;
    bool nearCaster = p.x >= 12u && p.x <= 17u && p.y >= 8u && p.y <= 18u;
    float z = nearCaster ? 3.45f : 4.f;
    bool changed = ExtentVariant.z == 1u && p.x >= 23u;
    if (changed) z += .5f;
    precise float depth = (40.f / (40.f - .1f)) * (1.f - (.1f / z));
    o.depth = sky ? 1.f : depth;
    o.normal = sky ? 0.f : float4(0.f, 0.f, -1.f, 1.f);
    bool motionValid = !sky && !(ExtentVariant.z == 1u && p.x % 7u == 0u);
    o.motion = motionValid ? float4(0.f, 0.f, 1.f, 4.f) : 0.f;
    return o;
}
