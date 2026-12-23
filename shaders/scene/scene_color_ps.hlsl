// Original GGE unlit scene fixture (MIT). Depth is produced by the fixed-function rasterizer.
#include "scene_interface.hlsli"

float4 PSMain(SceneVertex input) : SV_Target0
{
    return input.color;
}
