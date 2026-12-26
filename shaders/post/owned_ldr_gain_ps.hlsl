// Original GGE owned final-LDR gain (MIT). Explicit display-encoded sRGB
// UNORM color only: no HDR, depth, implied HUD stage or game source.
Texture2D<float4> FinalEncoded : register(t0);
cbuffer OwnedLdrGain : register(b0)
{
    float4 GainReserved;
};
float decodeSrgb(float c)
{
    return c <= 0.04045 ? c / 12.92 : pow(abs((c + 0.055) / 1.055), 2.4);
}
float encodeSrgb(float c)
{
    return c <= 0.0031308 ? 12.92 * c : 1.055 * pow(abs(c), 1.0 / 2.4) - 0.055;
}
float4 PSOwnedLdrGain(float4 screen : SV_Position) : SV_Target0
{
    const float4 v = FinalEncoded.Load(int3(int2(screen.xy), 0));
    const float gain = GainReserved.x;
    // The CPU never dispatches identity or invalid controls. This guard
    // nevertheless full-writes the exact original for a malformed CB.
    if (((asuint(gain)&0x7f800000u)==0x7f800000u) || gain < 0.5 || gain > 2.0 || gain == 1.0 ||
        any(asuint(GainReserved.yzw) != 0u)) return v;
    const float3 linearRgb = float3(decodeSrgb(v.r), decodeSrgb(v.g), decodeSrgb(v.b));
    const float3 adjusted = saturate(linearRgb * gain);
    return float4(encodeSrgb(adjusted.r), encodeSrgb(adjusted.g), encodeSrgb(adjusted.b), v.a);
}
