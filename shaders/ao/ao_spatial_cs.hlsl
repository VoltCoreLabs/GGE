// Original GGE, MIT. Optional current-frame AO denoise only: no change to
// depth reconstruction, original temporal history or lighting decomposition.
#include "ao_common.hlsli"
Texture2D<float4> ResolvedAo : register(t0);
Texture2D<float4> CurrentPosition : register(t1);
Texture2D<float4> CurrentNormal : register(t2);
RWTexture2D<float4> SpatialAo : register(u0);

bool rawFinite4(float4 a)
{
    return all((asuint(a)&0x7f800000u)!=0x7f800000u);
}
bool validFactor(float4 a)
{
    // Reject malformed integer support/reserved lanes before FTZ comparisons.
    uint4 b=asuint(a);
    if(!rawFinite4(a)||b.x<asuint(MinVisibility)||b.x>asuint(1.f)
       ||b.y>asuint(32.f)||b.z!=asuint(1.f)||(b.w&0x7fffffffu)!=0u)return false;
    return b.y==asuint(float(uint(a.y)));
}
bool metricPoint(float4 p)
{
    // Same qualified forward projection bounds as the current gather.
    return rawFinite4(p)&&asuint(p.w)==asuint(1.f)&&p.z>=.05f&&p.z<=1024.f
        &&all(abs(p.xy)<=2048.f);
}
bool metricNormal(float4 n)
{
    return rawFinite4(n)&&asuint(n.w)==asuint(1.f)&&all(abs(n.xyz)<=1.f)
        &&abs(dotOrdered(n.xyz,n.xyz)-1.f)<=NormalTolerance;
}
[numthreads(8,8,1)]
void CSAoSpatial(uint3 id:SV_DispatchThreadID)
{
    uint w,h;
    SpatialAo.GetDimensions(w,h);
    uint2 size=uint2(w,h);
    if(any(id.xy>=size)||any(size==0u)||any(size>4096u)||size.x*size.y>262144u)return;
    ResolvedAo.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentPosition.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 center=ResolvedAo.Load(int3(id.xy,0));
    float4 p=CurrentPosition.Load(int3(id.xy,0)),n=CurrentNormal.Load(int3(id.xy,0));
    if(!validFactor(center)||!metricPoint(p)||!metricNormal(n))
    {
        SpatialAo[id.xy]=float4(1,0,0,0); // invalid geometry/factor is neutral, never a new shadow
        return;
    }
    SpatialAo[id.xy]=center;
    // Do not import occlusion into a neutral receiver or unsupported center.
    if(center.x==1.f||center.y==0.f)return;
    float sum=4.f*center.x,weightSum=4.f,lo=center.x,hi=center.x;
    const float axialLimit=max(.025f,min(.1f,.02f*p.z));
    [unroll] for(int dy=-1;dy<=1;++dy){[unroll] for(int dx=-1;dx<=1;++dx)
    {
        if(dx==0&&dy==0)continue;
        int2 q=int2(id.xy)+int2(dx,dy);
        if(any(q<0)||any(q>=int2(size)))continue;
        float4 a=ResolvedAo.Load(int3(q,0)),qp=CurrentPosition.Load(int3(q,0)),qn=CurrentNormal.Load(int3(q,0));
        if(!validFactor(a)||a.y==0.f||!metricPoint(qp)||!metricNormal(qn))continue;
        precise float3 delta=qp.xyz-p.xyz;
        precise float axial=abs(delta.z),length2=dotOrdered(delta,delta);
        precise float cosine=dotOrdered(n.xyz,qn.xyz);
        // Reject unrelated silhouettes and different planes in METRES. Smooth
        // compact weights reach zero at each cutoff; never clamp edge texels.
        precise float plane=max(abs(dotOrdered(delta,n.xyz)),abs(dotOrdered(delta,qn.xyz)));
        if(axial>=axialLimit||length2>=.25f||plane>=.025f||cosine<=.95f)continue;
        float kernel=float((2-abs(dx))*(2-abs(dy)));
        float weight=kernel*(1.f-axial/axialLimit)*(1.f-length2/.25f)
                    *(1.f-plane/.025f)*saturate((cosine-.95f)/.05f);
        if(weight<=0.f)continue;
        sum+=weight*a.x;weightSum+=weight;lo=min(lo,a.x);hi=max(hi,a.x);
    }}
    if(weightSum==4.f||lo==hi)return;
    float visibility=clamp(.5f*center.x+.5f*sum/weightSum,lo,hi);
    if(visibility==center.x)return;
    // Keep the actual center support, validity and reserved bits. The spatial
    // output is presentation-only; never becomes the next temporal history.
    uint4 result=asuint(center);result.x=asuint(visibility);
    SpatialAo[id.xy]=asfloat(result);
}
