// Original GGE, MIT. Qualified native forward-perspective world geometry only.
bool extentValid(uint2 s){return all(s>0)&&all(s<=4096u)&&s.x*s.y<=262144u;}
bool projectionValid(float4 p){return all(isfinite(p))&&p.x>=.05f&&p.x<=10.f&&p.y>p.x+.01f&&p.y<=1024.f&&p.y/p.x<=4096.f&&all(p.zw>=.05f)&&all(p.zw<=2.f);}
// Examine raw sign/magnitude before arithmetic comparisons because SM5 may
// treat a negative subnormal as -0. Signed exact zero remains legal.
bool rawNonnegative1(float x)
{
    uint b=asuint(x);
    return (b&0x80000000u)==0u||(b&0x7fffffffu)==0u;
}
bool rawNonnegative(float4 c)
{
    return rawNonnegative1(c.x)&&rawNonnegative1(c.y)&&rawNonnegative1(c.z)&&rawNonnegative1(c.w);
}
bool depthValid(float d){return isfinite(d)&&rawNonnegative1(d)&&d<1.f;}
float orderedDot(float3 a,float3 b){precise float v=(a.x*b.x+a.y*b.y)+a.z*b.z;return v;}
bool normalValid(float4 n){return all(isfinite(n))&&n.w==1.f&&all(abs(n.xyz)<=1.f)&&abs(orderedDot(n.xyz,n.xyz)-1.f)<=1e-4f;}
bool radianceValid(float4 c){return all(isfinite(c))&&rawNonnegative(c)&&all(c.rgb<=64.f)&&c.a==1.f;}
bool albedoValid(float4 c){return all(isfinite(c))&&rawNonnegative(c)&&all(c.rgb<=1.f)&&c.a==1.f;}
static const float MinPositiveNormal=1.17549435e-38f;
bool baseValid(float4 c){return all(isfinite(c))&&rawNonnegative(c)&&all(c.rgb<=64.f)&&c.a<=1.f;}
bool layerValid(float4 c)
{
    uint4 bits=asuint(c)&0x7fffffffu;
    return all(isfinite(c))&&rawNonnegative(c)&&all(c.rgb<=64.f)&&c.a<=32.f&&c.a==floor(c.a)&&
        (bits.a==0u||bits.a>=0x00800000u)&&(bits.a!=0u||all(bits.rgb==0u));
}
bool lit(float4 c){return layerValid(c)&&c.a>0.f&&any(c.rgb>=MinPositiveNormal);}
float metricZ(float d,float4 p){precise float ratio=p.x/p.y;precise float v=p.x/(1.f-d*(1.f-ratio));return v;}
float3 atZ(uint2 px,uint2 e,float z,float4 p)
{
    precise float2 ndc=(float2(px)+.5f)/float2(e)*float2(2.f,-2.f)+float2(-1.f,1.f);
    precise float3 q=float3(ndc*p.zw*z,z);return q;
}
float3 reconstruct(uint2 q,uint2 e,float d,float4 p){return atZ(q,e,metricZ(d,p),p);}
bool projectPoint(float3 p,float4 projection,out float2 uv)
{
    uv=0.f;if(!all(isfinite(p))||p.z<projection.x||p.z>=projection.y)return false;
    precise float2 q=p.xy/(p.z*projection.zw)*float2(.5f,-.5f)+.5f;uv=q;
    return all(isfinite(uv))&&all(uv>=0.f)&&all(uv<1.f);
}
bool sameDepth(float a,float b){precise float delta=a-b;precise float cap=abs(a)*.02f;return abs(delta)<=max(.04f,cap);}
bool sameNormal(float4 a,float4 b){return normalValid(a)&&normalValid(b)&&orderedDot(a.xyz,b.xyz)>=.92f;}
