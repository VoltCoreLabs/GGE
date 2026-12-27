// Original GGE, MIT. Distinct owned clear-coat v2 with explicit material/coat
// masks, native D32 and known direct/ambient components. No inferred environment.
cbuffer MaterialLighting : register(b0)
{
    float4 Projection;
    float4 ToLightStrength;
    float4 DirectRadiance;
    float4 AmbientIrradiance;
    uint4 ExtentReserved;
};
Texture2D<float4> Original : register(t0);
Texture2D<float> DeviceDepth : register(t1);
Texture2D<float4> WorldNormal : register(t2);
Texture2D<float4> OwnedMaterial : register(t3);
Texture2D<float4> OwnedAlbedo : register(t4);
Texture2D<float4> OwnedOldDirect : register(t5);
Texture2D<float4> OwnedOldAmbient : register(t6);
Texture2D<float4> OwnedSkinProfile : register(t7);
Texture2D<float4> OwnedClearCoat : register(t8);
RWTexture2D<float4> MaterialColor : register(u0);
RWTexture2D<float4> DirectTarget : register(u1);
RWTexture2D<float4> AmbientTarget : register(u2);
RWTexture2D<float4> Diagnostic : register(u3);
static const float MinPositiveNormal=1.17549435e-38f;
static const float Pi=3.14159265358979323846f;
bool rawNN1(float x){uint b=asuint(x);return (b&0x80000000u)==0u||(b&0x7fffffffu)==0u;}
bool rawNN4(float4 x){return rawNN1(x.x)&&rawNN1(x.y)&&rawNN1(x.z)&&rawNN1(x.w);}
bool rawZero(float x){return (asuint(x)&0x7fffffffu)==0u;}
bool rawOne(float x){return asuint(x)==0x3f800000u;}
bool rawTwo(float x){return asuint(x)==0x40000000u;}
bool rawThree(float x){return asuint(x)==0x40400000u;}
bool zero4(float4 x){return all((asuint(x)&0x7fffffffu)==0u);}
bool normalOrZero1(float x){uint b=asuint(x)&0x7fffffffu;return b==0u||b>=0x00800000u;}
bool normalOrZero3(float3 x){return normalOrZero1(x.x)&&normalOrZero1(x.y)&&normalOrZero1(x.z);}
bool extentValid(uint2 s){return all(s>0)&&all(s<=4096u)&&s.x*s.y<=262144u;}
bool baseValid(float4 c){return all(isfinite(c))&&rawNN4(c)&&all(c.rgb<=64.f)&&c.a<=1.f;}
float orderedDot(float3 a,float3 b){precise float x=a.x*b.x;precise float y=a.y*b.y;precise float z=a.z*b.z;precise float xy=x+y;precise float d=xy+z;return d;}
bool unitValid(float3 n){precise float delta=orderedDot(n,n)-1.f;return all(isfinite(n))&&all(abs(n)<=1.f)&&abs(delta)<=1e-4f;}
bool normalValid(float4 n){return rawOne(n.w)&&unitValid(n.xyz);}
bool depthValid(float d){return isfinite(d)&&rawNN1(d)&&d<1.f;}
bool componentValid(float4 c,float cap){return all(isfinite(c))&&rawNN4(c)&&all(c.rgb<=cap)&&normalOrZero3(c.rgb)&&rawZero(c.w);}
bool controlsValid()
{
    return all(isfinite(Projection))&&Projection.x>=.05f&&Projection.x<=10.f&&Projection.y>Projection.x+.01f&&Projection.y<=1024.f
      &&Projection.y/Projection.x<=4096.f&&all(Projection.zw>=.05f)&&all(Projection.zw<=2.f)
      &&unitValid(ToLightStrength.xyz)&&isfinite(ToLightStrength.w)&&ToLightStrength.w>=MinPositiveNormal&&ToLightStrength.w<=1.f
      &&componentValid(DirectRadiance,8.f)&&componentValid(AmbientIrradiance,4.f)&&all(ExtentReserved.zw==0u);
}
bool sumFits(float a,float b,float base)
{
    float hi=max(a,b),lo=min(a,b);uint hb=asuint(hi)&0x7fffffffu,lb=asuint(lo)&0x7fffffffu,bb=asuint(base)&0x7fffffffu;
    if(hb>bb)return false;
    if(lb==0u||hi<base*.5f)return true;
    precise float rem=base-hi;
    return lb<=(asuint(rem)&0x7fffffffu);
}
uint materialClass(float4 m,float4 skin)
{
    if(!rawOne(m.w)||!isfinite(m.y)||m.y<.2f||m.y>1.f)return 0u;
    if(rawOne(m.x)&&rawZero(m.z)&&zero4(skin))return 1u;
    if(rawTwo(m.x)&&rawOne(m.z)&&zero4(skin))return 2u;
    if(rawThree(m.x)&&rawZero(m.z)&&all(isfinite(skin))&&rawNN4(skin)&&all(skin<=1.f)&&normalOrZero3(skin.rgb)&&normalOrZero1(skin.w))return 3u;
    return 0u;
}
float metricZ(float d){precise float r=Projection.x/Projection.y;precise float q=1.f-r;precise float v=d*q;precise float z=Projection.x/(1.f-v);return z;}
float3 viewAt(uint2 ip,float z)
{
    precise float2 uv=(float2(ip)+.5f)/float2(ExtentReserved.xy);
    precise float2 ndc=uv*float2(2.f,-2.f)+float2(-1.f,1.f);
    precise float2 xy=-ndc*Projection.zw*z;
    precise float3 v=float3(xy,-z);
    precise float3 result=v/sqrt(orderedDot(v,v));return result;
}
float smith(float x,float a2){return 2.f*x/(x+sqrt(a2+(1.f-a2)*x*x));}
float pow5(float x){float x2=x*x;return x2*x2*x;}
[numthreads(8,8,1)]
void CSMaterialClearCoat(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentReserved.xy;if(!extentValid(size)||any(id.xy>=size))return;
    uint w,h;
    Original.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    DeviceDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    WorldNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedMaterial.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedAlbedo.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedOldDirect.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedOldAmbient.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedSkinProfile.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedClearCoat.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    MaterialColor.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    DirectTarget.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    AmbientTarget.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    Diagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 base=Original.Load(int3(id.xy,0));uint4 raw=asuint(base);
    MaterialColor[id.xy]=baseValid(base)?asfloat(raw):0.f;DirectTarget[id.xy]=0.f;AmbientTarget[id.xy]=0.f;Diagnostic[id.xy]=0.f;
    if(!baseValid(base)||!controlsValid())return;
    float4 m=OwnedMaterial.Load(int3(id.xy,0)),skin=OwnedSkinProfile.Load(int3(id.xy,0));
    uint cls=materialClass(m,skin);if(cls==0u)return;
    float4 coat=OwnedClearCoat.Load(int3(id.xy,0));
    // All raw zero is the sole inactive coating. A skin surface, malformed
    // or subnormal nonzero weight has no qualified coat authority.
    bool coated=!zero4(coat);
    if(coated&&(cls==3u||!all(isfinite(coat))||!rawNN1(coat.x)||
       rawZero(coat.x)||!normalOrZero1(coat.x)||coat.x>1.f||coat.y<.2f||coat.y>1.f||
       !rawZero(coat.z)||!rawOne(coat.w)))return;
    float d=DeviceDepth.Load(int3(id.xy,0));float4 n=WorldNormal.Load(int3(id.xy,0));
    float4 albedo=OwnedAlbedo.Load(int3(id.xy,0)),oldD=OwnedOldDirect.Load(int3(id.xy,0)),oldA=OwnedOldAmbient.Load(int3(id.xy,0));
    if(!depthValid(d)||!normalValid(n)||!componentValid(albedo,1.f)||!componentValid(oldD,64.f)||!componentValid(oldA,64.f))return;
    [unroll] for(uint j=0u;j<3u;++j){if(!sumFits(oldD[j],oldA[j],base[j]))return;}
    precise float3 v=viewAt(id.xy,metricZ(d));precise float nv=min(orderedDot(n.xyz,v),1.f);if(nv<.05f)return;
    float nl=clamp(orderedDot(n.xyz,ToLightStrength.xyz),-1.f,1.f);
    float alpha=m.y*m.y,a2=alpha*alpha;
    float D=0.f,G=0.f,vh=1.f,nh=0.f;
    float3 halfVector=v+ToLightStrength.xyz;float len=sqrt(orderedDot(halfVector,halfVector));
    if(nl>0.f && len>1e-9f)
    {
        float3 H=halfVector/len;nh=saturate(orderedDot(n.xyz,H));vh=saturate(orderedDot(v,H));
        float denom=nh*nh*(a2-1.f)+1.f;D=a2/(Pi*denom*denom);
        G=smith(nv,a2)*smith(nl,a2);
    }
    float metallic=m.z;float3 f0=.04f+(albedo.rgb-.04f)*metallic;
    float3 F=f0+(1.f-f0)*pow5(1.f-vh),kd=(1.f-metallic)*(1.f-F);
    float fraction=cls==3u?skin.w:0.f;
    float3 diffuse=kd*albedo.rgb/Pi;
    if(cls==3u)diffuse*=((1.f-fraction)*max(nl,0.f)+0.5f*fraction*skin.rgb*abs(nl));
    else diffuse*=max(nl,0.f);
    float3 spec=nl>0.f?D*G*F/(4.f*nv):0.f;
    float3 targetD=clamp((diffuse+spec)*DirectRadiance.rgb,0.f,64.f);
    float3 targetA=clamp((1.f-metallic)*(1.f-f0)*albedo.rgb/Pi*((1.f-fraction)+0.5f*fraction*skin.rgb)*AmbientIrradiance.rgb,0.f,64.f);
    if(coated)
    {
        // Coverage-weighted dielectric lacquer over the existing base. The
        // incoming/outgoing Fresnel factors attenuate the substrate before
        // adding the separate GGX lobe; no duplicated diffuse/light budget.
        // Fixed F0=.04. This is a bounded single-scatter engineering proxy.
        float tView=.96f*(1.f-pow5(1.f-nv));
        float aCoat=coat.y*coat.y,c2=aCoat*aCoat;
        float3 directLobe=0.f;
        if(nl>0.f && len>1e-9f)
        {
            float tLight=.96f*(1.f-pow5(1.f-nl));
            float denom=nh*nh*(c2-1.f)+1.f;
            float coatD=c2/(Pi*denom*denom);
            float coatG=smith(nv,c2)*smith(nl,c2);
            float coatF=.04f+.96f*pow5(1.f-vh);
            float coatSpec=coatD*coatG*coatF/(4.f*nv);
            directLobe=(diffuse+spec)*(1.f-coat.x+coat.x*tView*tLight)+coat.x*coatSpec;
        }
        targetD=clamp(directLobe*DirectRadiance.rgb,0.f,64.f);
        // Existing known diffuse irradiance has no per-direction sample.
        // The cosine-hemisphere average of Schlick's (1-mu)^5 is 1/21.
        // Attenuate only the owned diffuse response; no environment lobe.
        float tAverage=.96f*(1.f-1.f/21.f);
        float ambientTransmission=1.f-coat.x+coat.x*tView*tAverage;
        targetA=clamp((1.f-metallic)*(1.f-f0)*albedo.rgb/Pi*AmbientIrradiance.rgb*ambientTransmission,0.f,64.f);
    }
    uint4 result=raw;
    [unroll] for(uint k=0u;k<3u;++k)
    {
        precise float target=targetD[k]+targetA[k];
        precise float withoutDirect=target-oldD[k];
        precise float delta=ToLightStrength.w*(withoutDirect-oldA[k]);
        if(abs(delta)>=MinPositiveNormal)result[k]=asuint(clamp(asfloat(raw[k])+delta,0.f,64.f));
    }
    MaterialColor[id.xy]=asfloat(result);DirectTarget[id.xy]=float4(targetD,0.f);AmbientTarget[id.xy]=float4(targetA,0.f);
    Diagnostic[id.xy]=float4(float(cls),nl,nv,1.f);
}
