// Original GGE, MIT. Conventional forward D32; no inferred sky or game source.
// First level is half-size, rounded up. Each inbounds source texel counts once.
cbuffer DepthHierarchy : register(b0)
{
    float4 Projection; // near, far, reserved zero, reserved zero
    uint4 SourceLevel; // original width, height, level=1, reserved zero
};
Texture2D<float> DeviceDepth : register(t0);
RWTexture2D<float4> MetricRange : register(u0); // min Z, max Z, valid count, footprint count
bool validProjection()
{
    return all((asuint(Projection)&0x7f800000u)!=0x7f800000u) && Projection.x>=.05f && Projection.x<=10.f &&
        Projection.y>Projection.x+.01f && Projection.y<=1024.f &&
        Projection.y<=Projection.x*4096.f && all(Projection.zw==0.f);
}
bool validDepth(float d)
{
    uint raw=asuint(d);
    // Reject raw negative nonzero including subnormals, NaN and infinity; -0 is depth zero.
    return (raw&0x7fffffffu)<0x3f800000u && ((raw&0x80000000u)==0u || raw==0x80000000u);
}
float metricZ(float deviceDepth)
{
    precise float ratio=Projection.x/Projection.y;
    precise float denom=1.f-deviceDepth*(1.f-ratio);
    precise float z=Projection.x/denom;
    return z;
}
[numthreads(8,8,1)]
void CSDepthHierarchySeed(uint3 id:SV_DispatchThreadID)
{
    uint w,h; MetricRange.GetDimensions(w,h);
    if(any(id.xy>=uint2(w,h)))return;
    uint sw,sh;DeviceDepth.GetDimensions(sw,sh);uint2 size=uint2(sw,sh);
    if(any(size!=SourceLevel.xy)||any(size<1u)||any(size>4096u)||SourceLevel.z!=1u||SourceLevel.w!=0u||any(uint2(w,h)!=(size+1u)/2u))
    { MetricRange[id.xy]=0.f; return; }
    uint2 origin=id.xy*2u;
    uint2 edge=min(uint2(2u,2u),size-origin);
    uint footprint=edge.x*edge.y;
    MetricRange[id.xy]=float4(0,0,0,float(footprint));
    if(!validProjection())return;
    float lo=0.f,hi=0.f; uint count=0u;
    [unroll] for(uint y=0u;y<2u;++y)
    {
        [unroll] for(uint x=0u;x<2u;++x)
        {
            if(x>=edge.x||y>=edge.y)continue;
            float d=DeviceDepth.Load(int3(origin+uint2(x,y),0));
            if(!validDepth(d))continue;
            float z=metricZ(d);
            if((asuint(z)&0x7f800000u)==0x7f800000u||z<=0.f)continue;
            if(count==0u){lo=z;hi=z;}else{lo=min(lo,z);hi=max(hi,z);}
            count++;
        }
    }
    MetricRange[id.xy]=float4(lo,hi,float(count),float(footprint));
}
