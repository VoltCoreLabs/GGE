// Original GGE, MIT. Half-resolution metric gather from actual coherent 2x2 cells.
#include "ao_reduced_common.hlsli"
RWTexture2D<float4> ReducedAo : register(u0); // visibility, representative tap support, actual full pixel x/y; invalid = [1,0,-1,-1]
static const float2 Dir[8]={float2(1,0),float2(0,1),float2(-1,0),float2(0,-1),
                            float2(.70710678f,.70710678f),float2(-.70710678f,.70710678f),float2(-.70710678f,-.70710678f),float2(.70710678f,-.70710678f)};
[numthreads(8,8,1)]
void CSAoReducedGather(uint3 id:SV_DispatchThreadID)
{
    uint w,h;ReducedAo.GetDimensions(w,h);if(any(id.xy>=uint2(w,h)))return;
    ReducedAo[id.xy]=float4(1,0,-1,-1);
    uint2 size=ExtentKernel.xy,halfSize=(size+1u)/2u;
    if(!validReducedFrame()||any(uint2(w,h)!=halfSize)||!qualifiedDimensions(size,halfSize))return;
    float4 range;if(!coherentRange(id.xy,size,range))return;
    uint2 rep=id.xy*2u,edge=min(uint2(2u,2u),size-rep);
    float3 center,normal;if(!receiver(rep,size,center,normal)||!rangeContains(range,center.z))return;
    // The deterministic representative is a real pixel, not average/invented geometry.
    // Reject mixed-depth, missing or different-normal cells, including partial odd edges.
    [unroll] for(uint y=0u;y<2u;++y){[unroll] for(uint x=0u;x<2u;++x){
        if(x>=edge.x||y>=edge.y)continue;
        float3 p,n;
        if(!receiver(rep+uint2(x,y),size,p,n)||!rangeContains(range,p.z)||
           abs(p.z-center.z)>sameDepth(center.z)||dotOrdered(n,normal)<.92f)return;
    }}
    precise float2 footprint=(Metric.x*float2(size))/(2.f*Projection.zw*center.z);
    float sum=0.f;uint support=0u;
    [loop] for(uint dir=0u;dir<8u;++dir)
    {
        if(dir>=ExtentKernel.z)break;
        [unroll] for(uint ring=1u;ring<=2u;++ring)
        {
            precise float fraction=float(ring)/float(3u);
            precise float2 displacement=(footprint*Dir[dir])*fraction;
            int2 offset=int2(round(displacement));
            if(all(offset==0))continue;
            int2 q=int2(rep)+offset;
            if(any(q<0)||any(q>=int2(size)))continue;
            float d=DeviceDepth.Load(int3(q,0));float4 n=WorldNormal.Load(int3(q,0));
            if(!reducedDepth(d)||!validNormal(n))continue;
            precise float3 p=reconstruct(uint2(q),size,d,Projection);precise float3 delta=p-center;
            precise float len2=dotOrdered(delta,delta);
            if(!isfinite(len2)||len2<=1e-8f||len2>=Metric.x*Metric.x||abs(delta.z)>Metric.x*.75f)continue;
            float len=sqrt(len2);float cosine=dot(normal,delta)/len;
            float angular=saturate((cosine-Metric.y)/(1.f-Metric.y));
            float radial=saturate(1.f-len/Metric.x);
            sum+=angular*radial*radial;support++;
        }
    }
    float visibility=1.f-.65f*saturate(3.f*Metric.z*sum/float(ExtentKernel.z*ExtentKernel.w));
    ReducedAo[id.xy]=float4(clamp(visibility,MinVisibility,1.f),float(support),float2(rep));
}
