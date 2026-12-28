// Original GGE, MIT. Current authored local density; same effective source as old fog.
// Actual old native transmittances drive the signed layer delta, not inferred opacity.
cbuffer FogVolume : register(b0)
{
    float4 Projection;
    float4 CameraDistance;
    float4 Medium;
    float4 SunDirection;
    float4 SunRadiance;
    float4 AmbientRadiance;
    float4 MediumTint;
    uint4 ExtentSteps;
    float4 DensityCenterRadius;
    float4 PeakDensity; // extinction per metre, yzw reserved zero
};
Texture2D<float4> OldFogColor : register(t0);
Texture2D<float4> OldOptical : register(t1);
Texture2D<float4> OldSamples : register(t2);
Texture2D<float4> Original : register(t3);
Texture2D<float4> Background : register(t4);
Texture2D<float4> FrontLayer : register(t5);
RWTexture2D<float4> DensityColor : register(u0);
RWTexture2D<float4> DensityDiagnostic : register(u1);
static const float MinPositiveNormal=1.17549435e-38f;
bool rawNN1(float x){uint b=asuint(x);return (b&0x80000000u)==0u||(b&0x7fffffffu)==0u;}
bool rawNN4(float4 x){return rawNN1(x.x)&&rawNN1(x.y)&&rawNN1(x.z)&&rawNN1(x.w);}
bool rawZero(float x){return (asuint(x)&0x7fffffffu)==0u;}
bool rawOne(float x){return asuint(x)==0x3f800000u;}
bool normalOrZero1(float x){uint u=asuint(x)&0x7fffffffu;return u==0u||u>=0x00800000u;}
bool normalOrZero3(float3 x){return normalOrZero1(x.x)&&normalOrZero1(x.y)&&normalOrZero1(x.z);}
bool extentValid(uint2 s){return all(s>0)&&all(s<=4096u)&&s.x*s.y<=262144u;}
bool baseValid(float4 c){return all(isfinite(c))&&rawNN4(c)&&all(c.rgb<=64.f)&&c.a<=1.f;}
bool lightValid(float4 c,float cap){return all(isfinite(c))&&rawNN4(c)&&all(c.rgb<=cap)&&normalOrZero3(c.rgb)&&rawZero(c.w);}
bool controlsValid()
{
    precise float x2=SunDirection.x*SunDirection.x;
    precise float y2=SunDirection.y*SunDirection.y;
    precise float z2=SunDirection.z*SunDirection.z;
    precise float xy=x2+y2;
    precise float norm=xy+z2;
    precise float delta=norm-1.f;
    return all(isfinite(Projection))&&Projection.x>=.05f&&Projection.x<=10.f&&Projection.y>Projection.x+.01f&&Projection.y<=1024.f
        &&Projection.y/Projection.x<=4096.f&&all(Projection.zw>=.05f)&&all(Projection.zw<=2.f)
        &&all(isfinite(CameraDistance))&&all(abs(CameraDistance.xyz)<=1024.f)&&CameraDistance.w>=5.f&&CameraDistance.w<=512.f
        &&all(isfinite(Medium))&&Medium.x>=MinPositiveNormal&&Medium.x<=.15f&&rawNN1(Medium.y)&&Medium.y<=2.f&&abs(Medium.z)<=1024.f&&Medium.w>=-.5f&&Medium.w<=.85f
        &&all(isfinite(SunDirection))&&all(abs(SunDirection.xyz)<=1.f)&&abs(delta)<=1e-4f&&rawZero(SunDirection.w)
        &&lightValid(SunRadiance,16.f)&&lightValid(AmbientRadiance,16.f)&&lightValid(MediumTint,1.f)
        &&(ExtentSteps.z==16u||ExtentSteps.z==32u||ExtentSteps.z==64u)&&ExtentSteps.w==0u;
}
bool densityValid()
{
    return all(isfinite(DensityCenterRadius))&&all(abs(DensityCenterRadius.xyz)<=1024.f)
        &&DensityCenterRadius.w>=.25f&&DensityCenterRadius.w<=128.f
        &&all(isfinite(PeakDensity))&&PeakDensity.x>=MinPositiveNormal&&PeakDensity.x<=.15f
        &&rawZero(PeakDensity.y)&&rawZero(PeakDensity.z)&&rawZero(PeakDensity.w);
}
float stableOpacity(float tau)
{
    return tau<.001f?tau*(1.f-tau*(.5f-tau*(1.f/6.f))):1.f-exp(-tau);
}
// Positive GL3 integrates this squared radial polynomial exactly in real
// arithmetic. Work in relative offsets, not differences of far roots.
float radial(float s,float h,float norm2,float radius2)
{
    precise float edge=clamp(((h-s)*(h+s))*norm2/radius2,0.f,1.f);
    return edge*edge;
}
bool localTau(float distance,float tc,float h,float norm2,float radius2,out float tau)
{
    tau=0.f;
    float a=max(-h,-tc),b=min(h,distance-tc);
    if(!isfinite(a)||!isfinite(b))return false;
    if(b<=a)return true;
    precise float halfSpan=(b-a)*.5f;
    precise float m=a+halfSpan;
    precise float shift=halfSpan*.7745966692f;
    if(!isfinite(halfSpan)||!isfinite(m)||!isfinite(shift)||halfSpan<=0.f)return false;
    precise float q=(5.f/9.f)*radial(m-shift,h,norm2,radius2)+(8.f/9.f)*radial(m,h,norm2,radius2)
        +(5.f/9.f)*radial(m+shift,h,norm2,radius2);
    precise float physicalSpan=min((b-a)*sqrt(norm2),2.f*DensityCenterRadius.w);
    precise float limit=PeakDensity.x*physicalSpan;
    precise float integral=PeakDensity.x*(halfSpan*sqrt(norm2))*q;
    if(!isfinite(physicalSpan)||!isfinite(limit)||!isfinite(integral)||limit<0.f||integral<0.f)return false;
    tau=min(integral,limit);
    return tau<=38.40001f;
}
float term(float light,float source,float nativeT,float opacity)
{
    precise float weight=nativeT*opacity;
    return (light-source)*weight;
}
uint lane(uint old,float back,float front,float cover,float light,float wb,float wf)
{
    precise float change=0.f;
    if(rawZero(cover))change=term(light,back,wb,1.f);
    else if(rawOne(cover))change=term(light,front,wf,1.f);
    else
    {
        precise float db=term(light,back,wb,1.f);
        precise float df=term(light,front,wf,1.f);
        change=db+(df-db)*cover;
    }
    if(!isfinite(change)||(asuint(change)&0x7fffffffu)<0x00800000u)return old;
    precise float updated=clamp(asfloat(old)+change,0.f,64.f);
    if((asuint(updated)&0x7f800000u)==0x7f800000u||updated==asfloat(old))return old;
    return asuint(updated);
}
[numthreads(8,8,1)]
void CSFogLocalDensity(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentSteps.xy;if(!extentValid(size)||any(id.xy>=size))return;
    uint w,h;
    OldFogColor.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OldOptical.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OldSamples.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    Original.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    Background.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    FrontLayer.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    DensityColor.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    DensityDiagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 old=OldFogColor.Load(int3(id.xy,0)),o=OldOptical.Load(int3(id.xy,0)),s=OldSamples.Load(int3(id.xy,0));
    uint4 raw=asuint(old);
    DensityColor[id.xy]=asfloat(raw);DensityDiagnostic[id.xy]=0.f;
    if(!baseValid(old)||!controlsValid()||!densityValid())return;
    float4 original=Original.Load(int3(id.xy,0)),back=Background.Load(int3(id.xy,0)),front=FrontLayer.Load(int3(id.xy,0));
    if(!baseValid(original)||!baseValid(back)||!baseValid(front)||asuint(original.a)!=raw.a)return;
    if(!all(isfinite(o))||!all(isfinite(s))||!rawNN4(o)||!rawNN4(s)
        ||!rawOne(s.z)||!rawZero(s.w)||s.y>1.f||!normalOrZero1(s.y)
        ||(s.x!=float(ExtentSteps.z)&&s.x!=float(ExtentSteps.z+1u))
        ||o.x<=0.f||o.x>CameraDistance.w||o.y>o.x||o.z>1.f||o.w>1.f||o.w<o.z)return;
    float cover=s.y;
    if(rawZero(cover)?(!rawZero(o.y)||!rawOne(o.w)||!rawZero(front.a))
        :(o.y<=0.f||asuint(front.a)!=asuint(cover)))return;
    precise float2 uv=(float2(id.xy)+.5f)/float2(size);
    precise float x=(uv.x*2.f-1.f)*Projection.z;
    precise float y=(uv.y*(-2.f)+1.f)*Projection.w;
    precise float xy=x*x+y*y;
    precise float lengthRay=sqrt(xy+1.f);
    precise float3 ray=float3(x,y,1.f)/lengthRay;
    precise float norm2=dot(ray,ray);
    if(!isfinite(norm2)||abs(norm2-1.f)>1e-4f)return;
    precise float3 delta=DensityCenterRadius.xyz-CameraDistance.xyz;
    precise float tc=dot(delta,ray)/norm2;
    precise float3 perpendicular=delta-ray*tc;
    precise float radius2=DensityCenterRadius.w*DensityCenterRadius.w;
    precise float remaining=radius2-dot(perpendicular,perpendicular);
    if(!isfinite(tc)||!isfinite(remaining)||remaining<=0.f)return;
    float hChord=sqrt(remaining/norm2);
    if(!isfinite(hChord)||hChord<=0.f)return;
    float tb=0.f,tf=0.f;
    [branch] if(!rawOne(cover))
    {
        if(!localTau(o.x,tc,hChord,norm2,radius2,tb))return;
    }
    else tb=0.f;
    if(!rawZero(cover))
    {
        if(!rawOne(cover)&&o.y==o.x)tf=tb;
        else if(!localTau(o.y,tc,hChord,norm2,radius2,tf))return;
    }
    if(!rawZero(cover)&&!rawOne(cover)&&tf>tb)return;
    if(tb<=0.f&&tf<=0.f)return;
    float g=Medium.w,mu=clamp(dot(ray,SunDirection.xyz),-1.f,1.f);
    float phaseBase=1.f+g*g-2.f*g*mu;
    float phase=(1.f-g*g)/(12.5663706f*pow(abs(phaseBase),1.5f));
    float3 light=clamp(MediumTint.rgb*(AmbientRadiance.rgb+SunRadiance.rgb*phase),0.f,64.f);
    precise float wb=o.z*stableOpacity(tb);
    precise float wf=o.w*stableOpacity(tf);
    if(any((asuint(light)&0x7f800000u)==0x7f800000u)||!isfinite(wb)||!isfinite(wf)||wb<0.f||wf<0.f||wb>1.f||wf>1.f)return;
    DensityColor[id.xy]=asfloat(uint4(
        lane(raw.x,back.x,front.x,cover,light.x,wb,wf),
        lane(raw.y,back.y,front.y,cover,light.y,wb,wf),
        lane(raw.z,back.z,front.z,cover,light.z,wb,wf),raw.w));
    // Integrated local optical depths for actual visible layer(s), explicit
    // old coverage, validity. No inferred transmittance or timing claim.
    DensityDiagnostic[id.xy]=float4(tb,tf,cover,1.f);
}
