// Original GGE reference pass (MIT). See shader-pack README for view formats.
Texture2D<float4> source_color : register(t0);

float4 PSMain(float4 pixel : SV_Position) : SV_Target0
{
    // D3D11 pixel centers are at (x+.5, y+.5); origin (0,0), equal extents.
    return source_color.Load(int3(int2(pixel.xy), 0));
}
