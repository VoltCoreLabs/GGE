// Original GGE, MIT. Qualified native forward-perspective owned lab only.
bool validProjection(float4 p)
{
    return all(isfinite(p))&&p.x>=.05f&&p.x<=10.f&&p.y>p.x+.01f&&p.y<=1024.f&&
        p.y/p.x<=4096.f&&all(p.zw>=.05f)&&all(p.zw<=2.f);
}
bool validExtent(uint2 e){return all(e>0)&&all(e<=4096u)&&e.x*e.y<=262144u;}
bool validDepth(float d){return isfinite(d)&&d>=0.f&&d<1.f;}
float orderedDot(float3 a,float3 b){precise float d=(a.x*b.x+a.y*b.y)+a.z*b.z;return d;}
bool normalValid(float4 n){return all(isfinite(n))&&n.w==1.f&&all(abs(n.xyz)<=1.f)&&abs(orderedDot(n.xyz,n.xyz)-1.f)<=1e-4f;}
bool materialValid(float4 m){return all(isfinite(m))&&all(m.xy>=0.f)&&all(m.xy<=1.f)&&m.z==1.f&&m.w==0.f;}
bool colorValid(float4 c){return all(isfinite(c))&&all(c.rgb>=0.f)&&all(c.rgb<=64.f)&&c.a>=0.f&&c.a<=1.f;}
bool reflectionValid(float4 c){return colorValid(c)&&c.a>0.f;}
float metricZ(float d,float4 p){precise float ratio=p.x/p.y;precise float z=p.x/(1.f-d*(1.f-ratio));return z;}
float3 pointAt(uint2 q,uint2 size,float d,float4 p)
{
    precise float2 ndc=(float2(q)+.5f)/float2(size)*float2(2.f,-2.f)+float2(-1.f,1.f);
    precise float z=metricZ(d,p);
    precise float3 qv=float3(ndc*p.zw*z,z);return qv;
}
bool projectPoint(float3 p,float4 projection,out float2 uv)
{
    uv=0.f;
    if(!all(isfinite(p))||p.z<projection.x||p.z>=projection.y)return false;
    precise float2 q=p.xy/(p.z*projection.zw)*float2(.5f,-.5f)+.5f;
    uv=q;return all(isfinite(q))&&all(q>=0.f)&&all(q<1.f);
}
bool hitValid(float4 h,uint2 size)
{
    return all(isfinite(h))&&h.w==1.f&&h.z>0.f&&all(h.xy>=0.f)&&all(h.xy<float2(size))&&all(h.xy==floor(h.xy));
}
bool sameDepth(float a,float b){precise float delta=a-b;precise float cap=abs(a)*.02f;return abs(delta)<=max(.04f,cap);}
bool sameNormal(float4 a,float4 b){return normalValid(a)&&normalValid(b)&&orderedDot(a.xyz,b.xyz)>=.92f;}
