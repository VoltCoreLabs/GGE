// Original GGE, MIT. Full-resolution edge-aware resolve of actual half samples.
// A missing compatible contributor is neutral, never guessed sky, black AO or a blur across a silhouette.
#include "ao_reduced_common.hlsli"
Texture2D<float4> ReducedAo : register(t3);
RWTexture2D<float4> FreshAo : register(u0);
RWTexture2D<float4> ViewPosition : register(u1);
bool sampleVisibility(uint2 tile,uint2 size,float3 center,float3 normal,out float visibility)
{
    visibility=1.f;float4 range;if(!coherentRange(tile,size,range))return false;
    float4 record=ReducedAo.Load(int3(tile,0));
    uint2 representative=tile*2u;
    if(any((asuint(record)&0x7f800000u)==0x7f800000u)||record.x<MinVisibility||record.x>1.f||
       record.y<0.f||record.y>float(ExtentKernel.z*ExtentKernel.w)||record.y!=floor(record.y)||
       any(record.zw!=float2(representative)))return false;
    float3 p,n;if(!receiver(representative,size,p,n)||!rangeContains(range,p.z))return false;
    float tolerance=sameDepth(center.z);
    if(abs(p.z-center.z)>tolerance||dotOrdered(normal,n)<.92f||center.z<range.x-tolerance||center.z>range.y+tolerance)return false;
    visibility=record.x;return true;
}
[numthreads(8,8,1)]
void CSAoEdgeUpsample(uint3 id:SV_DispatchThreadID)
{
    uint w,h;FreshAo.GetDimensions(w,h);if(any(id.xy>=uint2(w,h)))return;
    FreshAo[id.xy]=float4(1,0,0,0);
    uint vw,vh;ViewPosition.GetDimensions(vw,vh);if(any(id.xy>=uint2(vw,vh)))return;
    ViewPosition[id.xy]=0.f;
    uint2 size=ExtentKernel.xy,halfSize=(size+1u)/2u;
    uint rw,rh;ReducedAo.GetDimensions(rw,rh);
    if(!validReducedFrame()||any(uint2(w,h)!=size)||any(uint2(vw,vh)!=size)||any(uint2(rw,rh)!=halfSize)||!qualifiedDimensions(size,halfSize))return;
    float3 center,normal;if(!receiver(id.xy,size,center,normal))return;
    ViewPosition[id.xy]=float4(center,1.f);
    // Pixel centers to half-grid centers. Four actual candidate cells, no clamped duplicate at odd edges.
    precise float2 grid=(float2(id.xy)+.5f)*.5f-.5f;
    int2 base=int2(floor(grid));float2 f=frac(grid);
    float sum=0.f,weight=0.f;
    [unroll] for(int y=0;y<2;++y){[unroll] for(int x=0;x<2;++x){
        int2 q=base+int2(x,y);if(any(q<0)||any(q>=int2(halfSize)))continue;
        float a=(x==0?1.f-f.x:f.x)*(y==0?1.f-f.y:f.y);
        float value;if(a<=0.f||!sampleVisibility(uint2(q),size,center,normal,value))continue;
        sum+=a*value;weight+=a;
    }}
    // y=0 truthfully means no taps at this full pixel (interpolated representatives only).
    float visibility=1.f; if(weight>0.f)visibility=clamp(sum/weight,MinVisibility,1.f);
    FreshAo[id.xy]=float4(visibility,0,1,0);
}
