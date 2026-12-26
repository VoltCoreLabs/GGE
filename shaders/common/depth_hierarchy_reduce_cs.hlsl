// Original GGE, MIT. Reduce actual prior level; separate nonaliasing resources.
cbuffer DepthHierarchy : register(b0)
{
    float4 Reserved; // all zero, no mutable camera authority in a reduction
    uint4 SourceLevel; // original width, height, current level 2..12, reserved zero
};
Texture2D<float4> PreviousRange : register(t0);
RWTexture2D<float4> MetricRange : register(u0);
uint footprint(uint2 cell, uint span)
{
    uint2 remaining=SourceLevel.xy-cell*span;
    uint2 edge=min(uint2(span,span),remaining);
    return edge.x*edge.y; // <=4096^2, exactly representable in binary32
}
bool validChild(float4 r,uint expected)
{
    if(any((asuint(r)&0x7f800000u)==0x7f800000u)||r.w!=float(expected)||r.z<0.f||r.z>r.w||r.z!=floor(r.z))return false;
    // Counts are canonical nonnegative integer floats; raw sign/tiny words
    // must not become a valid zero by FTZ/DAZ during validation.
    uint countBits=asuint(r.z);
    if(countBits==0u)return all(asuint(r.xy)==0u);
    if(countBits<0x3f800000u || countBits>0x4b800000u)return false;
    return asuint(r.x)>=0x00800000u && asuint(r.x)<0x7f800000u && r.y>=r.x;
}
[numthreads(8,8,1)]
void CSDepthHierarchyReduce(uint3 id:SV_DispatchThreadID)
{
    uint w,h;MetricRange.GetDimensions(w,h);
    if(any(id.xy>=uint2(w,h)))return;
    uint pw,ph;PreviousRange.GetDimensions(pw,ph);uint2 prior=uint2(pw,ph);
    if(any(SourceLevel.xy<1u)||any(SourceLevel.xy>4096u)||SourceLevel.z<2u||SourceLevel.z>12u||SourceLevel.w!=0u||any(asuint(Reserved)!=0u))
    {MetricRange[id.xy]=0.f;return;}
    uint span=1u<<SourceLevel.z;
    uint childSpan=span/2u;
    if(any(prior!=(SourceLevel.xy+childSpan-1u)/childSpan)||any(uint2(w,h)!=(SourceLevel.xy+span-1u)/span)||all(prior==1u))
    {MetricRange[id.xy]=0.f;return;}
    uint expected=footprint(id.xy,span);
    MetricRange[id.xy]=float4(0,0,0,float(expected));
    uint2 origin=id.xy*2u;
    float lo=0.f,hi=0.f; uint count=0u;
    [unroll] for(uint y=0u;y<2u;++y)
    {
        [unroll] for(uint x=0u;x<2u;++x)
        {
            uint2 cell=origin+uint2(x,y);
            if(any(cell>=prior))continue;
            float4 r=PreviousRange.Load(int3(cell,0));
            // Corrupt input cannot manufacture a valid range. Never reinterpret missing data as sky.
            if(!validChild(r,footprint(cell,childSpan)))return;
            if(r.z==0.f)continue;
            if(count==0u){lo=r.x;hi=r.y;}else{lo=min(lo,r.x);hi=max(hi,r.y);}
            count+=uint(r.z);
        }
    }
    if(count<=expected)MetricRange[id.xy]=float4(lo,hi,float(count),float(expected));
}
