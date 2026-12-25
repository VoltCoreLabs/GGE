// Original GGE, MIT. Owned synthetic forward-perspective AO lab only.
static const float MinVisibility = .35f;
static const float NormalTolerance = 1e-4f;
bool validProjection(float4 p)
{
    return all(isfinite(p)) && p.x>=.05f && p.x<=10.f && p.y>p.x+.01f &&
           p.y<=1024.f && p.y/p.x<=4096.f && all(p.zw>=.05f) && all(p.zw<=2.f);
}
bool validDepth(float d){return isfinite(d)&&d>=0.f&&d<1.f;}
float metricZ(float deviceDepth,float4 projection)
{
    // Ordered binary32 reconstruction also controls the exact discrete footprint.
    precise float ratio=projection.x/projection.y;
    precise float denom=1.f-deviceDepth*(1.f-ratio);
    precise float z=projection.x/denom;
    return z;
}
float3 reconstruct(uint2 p,uint2 extent,float depth,float4 projection)
{
    float z=metricZ(depth,projection);
    precise float2 ndc=(float2(p)+.5f)/float2(extent)*float2(2.f,-2.f)+float2(-1.f,1.f);
    precise float3 viewPoint=float3(ndc*projection.zw*z,z);
    return viewPoint;
}
float dotOrdered(float3 a,float3 b){precise float v=((a.x*b.x+a.y*b.y)+a.z*b.z);return v;}
bool validNormal(float4 n)
{
    precise float e=((n.x*n.x+n.y*n.y)+n.z*n.z)-1.f;
    return all(isfinite(n))&&n.w==1.f&&all(abs(n.xyz)<=1.f)&&abs(e)<=NormalTolerance;
}
bool validAo(float4 a)
{
    // Explicit IEEE binary32 finite test: strict FXC diagnoses the inlined
    // isfinite intrinsic after the temporal fresh-value/neutral-value selection.
    return all((asuint(a)&0x7f800000u)!=0x7f800000u)&&a.x>=MinVisibility&&a.x<=1.f&&a.y>=0.f&&a.y<=32.f&&a.y==floor(a.y)&&a.z==1.f&&a.w==0.f;
}
bool validPoint(float4 p){return all(isfinite(p))&&p.w==1.f&&p.z>0.f;}
