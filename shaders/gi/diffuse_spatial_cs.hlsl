// Original GGE, MIT. Current-supported spatial diffuse reconstruction only.
// Filtered signals never enter the original joint temporal history.
#include "diffuse_common.hlsli"
cbuffer DiffuseSpatial : register(b0)
{
    float4 Projection;
    uint4 ExtentLane; // width, height, current enabled lanes, reserved zero
};
Texture2D<float4> ResolvedBounce : register(t0);
Texture2D<float4> ResolvedSky : register(t1);
Texture2D<float> CurrentDepth : register(t2);
Texture2D<float4> CurrentNormal : register(t3);
Texture2D<float4> CurrentAlbedo : register(t4);
RWTexture2D<float4> FilteredBounce : register(u0);
RWTexture2D<float4> FilteredSky : register(u1);
RWTexture2D<float4> SpatialDiagnostic : register(u2); // accepted bounce/sky taps, actual changed lane bits, zero

void accumulate(float4 center,float4 neighbor,float geometric,
                inout float3 difference,inout float total,inout uint taps)
{
    if(!lit(center)||!lit(neighbor)||abs(center.a-neighbor.a)>8.f)return;
    precise float3 delta=neighbor.rgb-center.rgb;
    if(any(abs(delta)>max(.025f,.35f*min(center.rgb,neighbor.rgb))))return;
    float weight=geometric*min(center.a,neighbor.a);
    if(!(weight>0.f))return;
    difference+=delta*weight;total+=weight;taps++;
}
float4 finishLane(float4 center,float3 difference,float total,uint taps)
{
    if(!lit(center)||taps==0u)return center;
    uint4 raw=asuint(center);
    [unroll] for(uint k=0u;k<3u;++k)
    {
        if(center[k]>=MinPositiveNormal)
        {
            precise float correction=difference[k]/total;
            if(abs(correction)>=MinPositiveNormal)
                raw[k]=asuint(clamp(center[k]+correction,0.f,64.f));
        }
    }
    return asfloat(raw);
}
[numthreads(8,8,1)]
void CSDiffuseSpatial(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentLane.xy;if(!extentValid(size)||any(id.xy>=size))return;
    uint w,h;ResolvedBounce.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ResolvedSky.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    CurrentAlbedo.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    FilteredBounce.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    FilteredSky.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    SpatialDiagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    FilteredBounce[id.xy]=0.f;FilteredSky[id.xy]=0.f;SpatialDiagnostic[id.xy]=0.f;
    if(!projectionValid(Projection)||ExtentLane.z<1u||ExtentLane.z>3u||ExtentLane.w!=0u)return;
    float d=CurrentDepth.Load(int3(id.xy,0));float4 n=CurrentNormal.Load(int3(id.xy,0)),a=CurrentAlbedo.Load(int3(id.xy,0));
    if(!depthValid(d)||!normalValid(n)||!albedoValid(a))return;
    precise float3 centerPos=reconstruct(id.xy,size,d,Projection);
    if(orderedDot(n.xyz,centerPos)>=-.001f)return;
    float4 b=ResolvedBounce.Load(int3(id.xy,0)),s=ResolvedSky.Load(int3(id.xy,0));
    if((ExtentLane.z&1u)==0u||!layerValid(b))b=0.f;
    if((ExtentLane.z&2u)==0u||!layerValid(s))s=0.f;
    FilteredBounce[id.xy]=b;FilteredSky[id.xy]=s;
    if(!lit(b)&&!lit(s))return; // preserve true unsupported current lanes
    float3 bd=0.f,sd=0.f;float bw=4.f*b.a,sw=4.f*s.a;uint bc=0u,sc=0u;
    [unroll] for(int dy=-1;dy<=1;++dy){[unroll] for(int dx=-1;dx<=1;++dx)
    {
        if(dx==0&&dy==0)continue;
        int2 q=int2(id.xy)+int2(dx,dy);if(any(q<0)||any(q>=int2(size)))continue;
        float qd=CurrentDepth.Load(int3(q,0));float4 qn=CurrentNormal.Load(int3(q,0)),qa=CurrentAlbedo.Load(int3(q,0));
        if(!depthValid(qd)||!normalValid(qn)||!albedoValid(qa)||any(asuint(a)!=asuint(qa)))continue;
        precise float3 qp=reconstruct(uint2(q),size,qd,Projection);
        if(orderedDot(qn.xyz,qp)>=-.001f)continue;
        float cosine=min(orderedDot(n.xyz,qn.xyz),1.f);if(cosine<=.95f)continue;
        float cap=max(.01f,.015f*min(centerPos.z,qp.z));
        precise float dz=abs(qp.z-centerPos.z);if(dz>=cap)continue;
        precise float3 delta=qp-centerPos;
        float plane=max(abs(orderedDot(n.xyz,delta)),abs(orderedDot(qn.xyz,delta)));
        if(plane>=.025f)continue;
        float geometric=(dx==0||dy==0?2.f:1.f)*((cosine-.95f)/.05f)*(1.f-dz/cap)*(1.f-plane/.025f);
        if(!(geometric>0.f))continue;
        if(lit(b))accumulate(b,ResolvedBounce.Load(int3(q,0)),geometric,bd,bw,bc);
        if(lit(s))accumulate(s,ResolvedSky.Load(int3(q,0)),geometric,sd,sw,sc);
    }}
    float4 fb=finishLane(b,bd,bw,bc),fs=finishLane(s,sd,sw,sc);
    FilteredBounce[id.xy]=fb;FilteredSky[id.xy]=fs;
    uint changed=(any(asuint(fb.rgb)!=asuint(b.rgb))?1u:0u)|(any(asuint(fs.rgb)!=asuint(s.rgb))?2u:0u);
    SpatialDiagnostic[id.xy]=float4(float(bc),float(sc),float(changed),0.f);
}
