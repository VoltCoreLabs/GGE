// Original GGE, MIT. Qualified directional light and typed native geometry only.
static const float MinPositiveNormal=1.17549435e-38f;
bool rawNN1(float x){uint b=asuint(x);return (b&0x80000000u)==0u||(b&0x7fffffffu)==0u;}
bool rawNN(float4 x){return rawNN1(x.x)&&rawNN1(x.y)&&rawNN1(x.z)&&rawNN1(x.w);}
bool rawZero(float x){return (asuint(x)&0x7fffffffu)==0u;}
bool rawOne(float x){return asuint(x)==0x3f800000u;}
bool bitFlag(float x){return rawZero(x)||rawOne(x);}
bool extentValid(uint2 s){return all(s>0)&&all(s<=4096u)&&s.x*s.y<=262144u;}
bool projectionValid(float4 p){return all(isfinite(p))&&p.x>=.05f&&p.x<=10.f&&p.y>p.x+.01f&&p.y<=1024.f&&p.y/p.x<=4096.f&&all(p.zw>=.05f)&&all(p.zw<=2.f);}
bool depthValid(float d){return isfinite(d)&&rawNN1(d)&&d<1.f;}
float orderedDot(float3 a,float3 b){precise float v=(a.x*b.x+a.y*b.y)+a.z*b.z;return v;}
bool normalValid(float4 n){return all(isfinite(n))&&rawOne(n.w)&&all(abs(n.xyz)<=1.f)&&abs(orderedDot(n.xyz,n.xyz)-1.f)<=1e-4f;}
bool maskValid(float4 m){return bitFlag(m.x)&&bitFlag(m.y)&&rawOne(m.z)&&rawZero(m.w);}
bool baseValid(float4 c){return all(isfinite(c))&&rawNN(c)&&all(c.rgb<=64.f)&&c.a<=1.f;}
bool directValid(float4 b,float4 d)
{
    // Finite nonnegative IEEE binary32 magnitude ordering retains subnormals;
    // a float comparison under SM5 FTZ could authorize tiny > zero.
    uint3 bb=asuint(b.rgb)&0x7fffffffu,dd=asuint(d.rgb)&0x7fffffffu;
    return baseValid(b)&&all(isfinite(d))&&rawNN(d)&&rawZero(d.a)&&all(dd<=bb);
}
bool shadowValid(float4 a){return all(isfinite(a))&&rawNN(a)&&a.x<1.f&&a.y>=.08f&&a.y<=3.f&&rawOne(a.z)&&rawZero(a.w);}
bool hitValid(float4 h,uint2 size){return all(isfinite(h))&&rawNN(h)&&rawOne(h.w)&&h.z>0.f&&all(h.xy<float2(size))&&all(h.xy==floor(h.xy))&&
    ((asuint(h.x)&0x7fffffffu)==0u||h.x>=MinPositiveNormal)&&((asuint(h.y)&0x7fffffffu)==0u||h.y>=MinPositiveNormal);}
float metricZ(float d,float4 p){precise float ratio=p.x/p.y;precise float v=p.x/(1.f-d*(1.f-ratio));return v;}
float3 reconstruct(uint2 q,uint2 e,float d,float4 p)
{
    precise float2 ndc=(float2(q)+.5f)/float2(e)*float2(2.f,-2.f)+float2(-1.f,1.f);
    precise float z=metricZ(d,p);
    precise float3 qv=float3(ndc*p.zw*z,z);return qv;
}
bool projectPoint(float3 p,float4 projection,out float2 uv)
{
    uv=0.f;if(!all(isfinite(p))||p.z<projection.x||p.z>=projection.y)return false;
    precise float2 q=p.xy/(p.z*projection.zw)*float2(.5f,-.5f)+.5f;uv=q;
    return all(isfinite(uv))&&all(uv>=0.f)&&all(uv<1.f);
}
bool sameDepth(float a,float b){precise float delta=a-b;precise float cap=abs(a)*.02f;return abs(delta)<=max(.035f,cap);}
bool sameNormal(float4 a,float4 b){return normalValid(a)&&normalValid(b)&&orderedDot(a.xyz,b.xyz)>=.92f;}
