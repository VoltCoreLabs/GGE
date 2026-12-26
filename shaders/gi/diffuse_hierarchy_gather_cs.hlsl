// Original GGE, MIT. Same discrete joint diffuse gather with conservative shared depth visibility proof.
// Bounded deterministic metric quadrature, no screen-edge synthesis or bounced feedback.
#include "diffuse_common.hlsli"
cbuffer DiffuseFrame : register(b0)
{
    float4 Projection;
    float4 Settings; // radius metres, occlusion thickness metres, bounce strength, sky strength
    uint4 ExtentKernel; // extent, dirs, rings
};
Texture2D<float> DeviceDepth : register(t0);
Texture2D<float4> WorldNormal : register(t1);
Texture2D<float4> DirectRadiance : register(t2);
Texture2D<float4> DiffuseAlbedo : register(t3);
Texture2D<float4> ExplicitSky : register(t4);
Texture2D<float4> Range2 : register(t5);
Texture2D<float4> Range4 : register(t6);
Texture2D<float4> Range8 : register(t7);
RWTexture2D<float4> FreshBounce : register(u0); // RGB plus integer support count
RWTexture2D<float4> FreshSky : register(u1); // separate RGB plus integer support count
RWTexture2D<float4> GatherDiagnostic : register(u2); // bounce support, sky support, blocked candidate count, reserved
RWTexture2D<float4> VisibilityCounts : register(u3); // omitted, hierarchy probes, actual visibility D32 loads, reserved zero
static const float2 Dir[8]={float2(1,0),float2(0,1),float2(-1,0),float2(0,-1),
 float2(.70710678f,.70710678f),float2(-.70710678f,.70710678f),float2(-.70710678f,-.70710678f),float2(.70710678f,-.70710678f)};
// Compute every original discrete interior point and integer texel, not
// interpolated/projected endpoints. Min/max here are the three EXACT observed
// texel coordinates; all fit the same tile iff their tile indices coincide.
bool proveVisible(float3 a,float3 b,inout uint probes)
{
    uint2 size=ExtentKernel.xy,lo=0u,hi=0u;float maxZ=0.f;
    [unroll] for(uint j=1u;j<=3u;++j)
    {
        precise float3 q=a+(b-a)*(float(j)*.25f);float2 uv;
        if(!projectPoint(q,Projection,uv))return false;
        precise float2 screen=uv*float2(size);uint2 px=uint2(screen);if(any(px>=size))return false;
        if(j==1u){lo=px;hi=px;}else{lo=min(lo,px);hi=max(hi,px);}
        maxZ=max(maxZ,q.z);
    }
    precise float margin=max(.004f,maxZ*.005f);
    precise float ceiling=maxZ+margin;
    // Strictly FRONT of EVERY actual opaque sample. More conservative than
    // old depth+thickness acceptance; no clear-sky authority is skipped.
    uint span=8u;
    [loop] for(uint level=0u;level<3u;++level)
    {
        uint2 tile=lo/span;
        if(all(tile==hi/span))
        {
            uint2 edge=min(uint2(span,span),size-tile*span);
            float footprint=float(edge.x*edge.y);
            float4 cell;
            probes++;
            if(span==8u)cell=Range8.Load(int3(tile,0));
            else if(span==4u)cell=Range4.Load(int3(tile,0));
            else cell=Range2.Load(int3(tile,0));
            if(all(isfinite(cell))&&cell.x>ceiling&&cell.y>=cell.x&&cell.z==footprint&&cell.w==footprint)return true;
        }
        span/=2u;
    }
    return false;
}
bool visible(float3 a,float3 b,inout uint omitted,inout uint probes,inout uint loads)
{
    if(proveVisible(a,b,probes)){omitted+=3u;return true;}
    // No proof: unchanged original ordered D32/explicit-sky/thickness checks.
    uint2 size=ExtentKernel.xy;
    [unroll] for(uint j=1u;j<=3u;++j)
    {
        precise float3 q=a+(b-a)*(float(j)*.25f);float2 uv;
        if(!projectPoint(q,Projection,uv))return false;
        precise float2 screen=uv*float2(size);uint2 px=uint2(screen);if(any(px>=size))return false;
        loads++;float d=DeviceDepth.Load(int3(px,0));
        if(d==1.f&&radianceValid(ExplicitSky.Load(int3(px,0))))continue;
        if(!depthValid(d)||q.z>metricZ(d,Projection)+Settings.y)return false;
    } return true;
}
void gather(uint3 id,inout uint omitted,inout uint probes,inout uint loads)
{
    uint2 size=ExtentKernel.xy;if(!extentValid(size)||any(id.xy>=size))return;
    uint w,h;DeviceDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    WorldNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    DirectRadiance.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    DiffuseAlbedo.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ExplicitSky.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    FreshBounce.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    FreshSky.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    GatherDiagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    Range2.GetDimensions(w,h);if(any(uint2(w,h)!=(size+1u)/2u))return;
    Range4.GetDimensions(w,h);if(any(uint2(w,h)!=(size+3u)/4u))return;
    Range8.GetDimensions(w,h);if(any(uint2(w,h)!=(size+7u)/8u))return;
    FreshBounce[id.xy]=0.f;FreshSky[id.xy]=0.f;GatherDiagnostic[id.xy]=0.f;
    if(!projectionValid(Projection)||!all(isfinite(Settings))||Settings.x<.5f||Settings.x>5.f||Settings.y<.025f||Settings.y>.25f||
       !rawNonnegative(Settings)||any(Settings.zw>1.f)||
       !((ExtentKernel.z==4u&&ExtentKernel.w==2u)||(ExtentKernel.z==8u&&(ExtentKernel.w==2u||ExtentKernel.w==4u))))return;
    bool bounceOn=Settings.z>=MinPositiveNormal,skyOn=Settings.w>=MinPositiveNormal;
    if(!bounceOn&&!skyOn)return;
    float d=DeviceDepth.Load(int3(id.xy,0));float4 n=WorldNormal.Load(int3(id.xy,0)),albedo=DiffuseAlbedo.Load(int3(id.xy,0));
    if(!depthValid(d)||!normalValid(n)||!albedoValid(albedo))return;
    precise float3 center=reconstruct(id.xy,size,d,Projection);
    if(orderedDot(n.xyz,center)>=-.001f)return;
    precise float3 origin=center+n.xyz*.06f;
    precise float2 footprint=(Settings.x*float2(size))/(2.f*Projection.zw*metricZ(d,Projection));
    float3 bounce=0.f,sky=0.f;uint bc=0u,sc=0u,blocked=0u;float denom=float(ExtentKernel.z*ExtentKernel.w);
    [loop] for(uint dir=0u;dir<8u;++dir)
    {
        if(dir>=ExtentKernel.z)break;
        [loop] for(uint ring=1u;ring<=4u;++ring)
        {
            if(ring>ExtentKernel.w)break;
            precise float fraction=float(ring)/float(ExtentKernel.w+1u);
            precise float2 offsetf=(footprint*Dir[dir])*fraction;int2 offset=int2(round(offsetf));if(all(offset==0))continue;
            int2 q=int2(id.xy)+offset;if(any(q<0)||any(q>=int2(size)))continue;
            float qd=DeviceDepth.Load(int3(q,0));float4 sk=ExplicitSky.Load(int3(q,0));bool isSky=qd==1.f&&radianceValid(sk);
            if(isSky&&!skyOn||!isSky&&!bounceOn)continue;
            float4 source,emitterNormal;
            precise float3 target;
            if(isSky){target=atZ(uint2(q),size,center.z+Settings.x*.6f,Projection);source=sk;emitterNormal=0.f;}
            else{
                source=DirectRadiance.Load(int3(q,0));emitterNormal=WorldNormal.Load(int3(q,0));
                if(!depthValid(qd)||!normalValid(emitterNormal)||!radianceValid(source))continue;
                target=reconstruct(uint2(q),size,qd,Projection);
            }
            if(target.z>=Projection.y)continue;
            precise float3 delta=target-center;precise float dist=sqrt(orderedDot(delta,delta));
            if(!isfinite(dist)||dist<=.08f||dist>=Settings.x)continue;
            precise float3 direction=delta/dist;
            float receiver=max(orderedDot(n.xyz,direction),0.f);
            float emitter=isSky?max(direction.y,0.f):max(orderedDot(emitterNormal.xyz,-direction),0.f);
            if(receiver<=0.f||emitter<=0.f)continue;
            if(!visible(origin,target,omitted,probes,loads)){blocked++;continue;}
            float radial=1.f-dist/Settings.x;float weight=receiver*emitter*radial*radial/denom;
            if(isSky){sky+=source.rgb*albedo.rgb*Settings.w*weight;sc++;}
            else{bounce+=source.rgb*albedo.rgb*Settings.z*weight;bc++;}
        }
    }
    FreshBounce[id.xy]=float4(clamp(bounce,0.f,64.f),float(bc));
    FreshSky[id.xy]=float4(clamp(sky,0.f,64.f),float(sc));
    GatherDiagnostic[id.xy]=float4(float(bc),float(sc),float(blocked),0.f);
}

[numthreads(8,8,1)]
void CSDiffuseHierarchyGather(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentKernel.xy;uint w,h;VisibilityCounts.GetDimensions(w,h);
    if(!extentValid(size)||any(id.xy>=size)||any(uint2(w,h)!=size))return;
    uint omitted=0u,probes=0u,loads=0u;
    gather(id,omitted,probes,loads);
    VisibilityCounts[id.xy]=float4(float(omitted),float(probes),float(loads),0.f);
}
