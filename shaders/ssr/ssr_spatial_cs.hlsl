// Original GGE, MIT. Current valid SSR only. Roughness-controlled, conservative
// coplanar spatial filtering; neither a new ray nor a prior-image feedback path.
#include "ssr_common.hlsli"
Texture2D<float4> ResolvedReflection : register(t0);
Texture2D<float4> CurrentHit : register(t1);
Texture2D<float> CurrentDepth : register(t2);
Texture2D<float4> CurrentNormal : register(t3);
Texture2D<float4> CurrentMaterial : register(t4);
RWTexture2D<float4> SpatialReflection : register(u0);

bool rawBound(float value,float upper)
{
    uint b=asuint(value),m=b&0x7fffffffu;
    return ((b&0x80000000u)==0u||m==0u)&&m<=asuint(upper);
}
bool normalRaw(float4 n)
{
    return all((asuint(n)&0x7f800000u)!=0x7f800000u)&&asuint(n.w)==asuint(1.f)
        &&all(abs(n.xyz)<=1.f)&&abs(orderedDot(n.xyz,n.xyz)-1.f)<=1.e-4f;
}
bool materialRaw(float4 m)
{
    return rawBound(m.x,1.f)&&rawBound(m.y,1.f)&&asuint(m.z)==asuint(1.f)
        &&(asuint(m.w)&0x7fffffffu)==0u;
}
bool depthRaw(float d)
{
    return rawBound(d,1.f)&&(asuint(d)&0x7fffffffu)<asuint(1.f);
}
bool signalRaw(float4 a)
{
    return rawBound(a.x,64.f)&&rawBound(a.y,64.f)&&rawBound(a.z,64.f)
        &&rawBound(a.w,1.f)&&asuint(a.w)>=0x00800000u&&a.w>0.f;
}
bool hitRaw(float4 h,uint2 size)
{
    if(asuint(h.w)!=asuint(1.f)||asuint(h.z)<asuint(.05f)||asuint(h.z)>asuint(1024.f)
       ||!rawBound(h.x,float(size.x-1u))||!rawBound(h.y,float(size.y-1u)))return false;
    return all(asuint(h.xy)==asuint(float2(uint2(h.xy))));
}
struct SurfaceData
{
    float4 signal;
    float4 hit;
    float depth;
    float4 normal;
    float4 material;
    uint2 target;
    float hitDepth;
    float4 hitNormal;
    float4 hitMaterial;
};
bool qualify(uint2 receiver,uint2 size,out SurfaceData lane)
{
    lane=(SurfaceData)0;
    lane.signal=ResolvedReflection.Load(int3(receiver,0));
    // A current miss, even with bright neighbors, never becomes a reflection.
    if(!signalRaw(lane.signal))return false;
    lane.hit=CurrentHit.Load(int3(receiver,0));
    if(!hitRaw(lane.hit,size))return false;
    lane.target=uint2(lane.hit.xy);
    if(all(lane.target==receiver))return false;
    lane.depth=CurrentDepth.Load(int3(receiver,0));
    lane.normal=CurrentNormal.Load(int3(receiver,0));
    lane.material=CurrentMaterial.Load(int3(receiver,0));
    if(!depthRaw(lane.depth)||!normalRaw(lane.normal)||!materialRaw(lane.material)
       ||lane.material.x>=.9f||lane.material.y<=0.f)return false;
    lane.hitDepth=CurrentDepth.Load(int3(lane.target,0));
    lane.hitNormal=CurrentNormal.Load(int3(lane.target,0));
    lane.hitMaterial=CurrentMaterial.Load(int3(lane.target,0));
    return depthRaw(lane.hitDepth)&&normalRaw(lane.hitNormal)&&materialRaw(lane.hitMaterial);
}
bool compatible(SurfaceData center,SurfaceData neighbor)
{
    // Exact equality of actual D32 texels, not a threshold in nonlinear depth
    // pretending to be metres. The metric hit is from the exact current trace.
    // Conservative equal-depth surface subset; slanted/disconnected hits miss
    // the filter instead of inferring geometry from incompatible samples.
    return asuint(center.depth)==asuint(neighbor.depth)
        &&asuint(center.hitDepth)==asuint(neighbor.hitDepth)
        &&asuint(center.hit.z)==asuint(neighbor.hit.z)
        &&all(asuint(center.material)==asuint(neighbor.material))
        &&all(asuint(center.hitMaterial)==asuint(neighbor.hitMaterial))
        &&orderedDot(center.normal.xyz,neighbor.normal.xyz)>=.98f
        &&orderedDot(center.hitNormal.xyz,neighbor.hitNormal.xyz)>=.98f
        &&all(abs(int2(center.target)-int2(neighbor.target))<=2);
}
[numthreads(8,8,1)]
void CSSsrSpatial(uint3 id:SV_DispatchThreadID)
{
    uint w,h;SpatialReflection.GetDimensions(w,h);uint2 size=uint2(w,h);
    if(!validExtent(size)||any(id.xy>=size))return;
    ResolvedReflection.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentHit.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentMaterial.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    SurfaceData center;
    if(!qualify(id.xy,size,center)){SpatialReflection[id.xy]=0.f;return;}
    SpatialReflection[id.xy]=center.signal;
    // Exact polished/mirror endpoint and known material roughness only.
    if(center.material.x<=.125f)return;
    const float amount=.5f*saturate((center.material.x-.125f)/.775f);
    float3 sum=4.f*center.signal.rgb,lo=center.signal.rgb,hi=center.signal.rgb;
    float weightSum=4.f;
    uint3 differences=0u;
    [unroll] for(int dy=-1;dy<=1;++dy){[unroll] for(int dx=-1;dx<=1;++dx)
    {
        if(dx==0&&dy==0)continue;
        int2 q=int2(id.xy)+int2(dx,dy);
        if(any(q<0)||any(q>=int2(size)))continue;
        SurfaceData neighbor;
        if(!qualify(uint2(q),size,neighbor)||!compatible(center,neighbor))continue;
        // Symmetric 3x3 triangular spatial weight, neighbor confidence only.
        // Never increase/reuse a neighbor's confidence as the receiver's.
        float weight=float((2-abs(dx))*(2-abs(dy)))*neighbor.signal.a;
        sum+=weight*neighbor.signal.rgb;weightSum+=weight;
        lo=min(lo,neighbor.signal.rgb);hi=max(hi,neighbor.signal.rgb);
        differences|=asuint(center.signal.rgb)^asuint(neighbor.signal.rgb);
    }}
    if(weightSum==4.f||all(differences==0u))return;
    float3 filtered=clamp(lerp(center.signal.rgb,sum/weightSum,amount),lo,hi);
    uint4 result=asuint(center.signal);
    [unroll] for(uint k=0;k<3;++k)
    {
        // Preserve unchanged raw channels (including signed zero/tiny values)
        // and exact center confidence. The spatial texture is not history.
        if(differences[k]!=0u&&filtered[k]!=center.signal[k])result[k]=asuint(filtered[k]);
    }
    SpatialReflection[id.xy]=asfloat(result);
}
