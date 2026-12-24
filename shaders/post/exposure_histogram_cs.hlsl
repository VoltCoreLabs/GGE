// Original GGE exposure meter, synthetic pre-UI HDR only. 256 bounded log2 bins, EV [-12,12].
// The owning host clears the exact 256×R32_UINT UAV before dispatch. No CPU readback.
Texture2D<float4> SceneRadiance : register(t0);
RWBuffer<uint> HistogramOut : register(u0);
groupshared uint LocalBins[256];

[numthreads(16,16,1)]
void CSHistogram(uint3 pixel : SV_DispatchThreadID, uint lane : SV_GroupIndex)
{
    LocalBins[lane]=0;
    GroupMemoryBarrierWithGroupSync();
    uint width,height;
    SceneRadiance.GetDimensions(width,height);
    if (pixel.x<width && pixel.y<height && width<=4096 && height<=4096)
    {
        const float4 v=SceneRadiance.Load(int3(pixel.xy,0));
        if (all(isfinite(v)) && all(v.rgb>=0.0) && v.a>0.0 && v.a<=1.0)
        {
            const float p=max(v.r,max(v.g,v.b));
            // Any peak >= 65536 guarantees luminance > 4096 even for pure blue (0.0722).
            // Treat it directly as the bright endpoint. Reciprocal(FLT_MAX) can flush to zero
            // on a physical GPU; normalizing first would incorrectly meter a white flash as black.
            float logY=-12.0;
            if(p>=65536.0) logY=12.0;
            else if(p>0.000244140625) logY=clamp(log2(max(dot(v.rgb,float3(0.2126,0.7152,0.0722)),0.000244140625)),-12.0,12.0);
            const uint bin=min(255u,(uint)((logY+12.0)*(256.0/24.0)));
            InterlockedAdd(LocalBins[bin],1u);
        }
    }
    // Even lanes beyond odd/nonmultiple extents must reach both barriers.
    GroupMemoryBarrierWithGroupSync();
    const uint count=LocalBins[lane];
    if(count>0) InterlockedAdd(HistogramOut[lane],count);
}
