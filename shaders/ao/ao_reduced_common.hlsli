// Original GGE, MIT. Shared reduced AO ABI. Exact same metric convention as G02.
#include "ao_common.hlsli"
cbuffer AoReducedFrame : register(b0)
{
    float4 Projection; // near, far, tan half-FOV X/Y; conventional forward D32
    float4 Metric; // radius metres, angular bias, positive user strength, reserved zero
    uint4 ExtentKernel; // full source xy, directions 4/8, rings exactly 2
};
Texture2D<float> DeviceDepth : register(t0);
Texture2D<float4> WorldNormal : register(t1);
Texture2D<float4> DepthRange : register(t2); // exact current shared level 1
bool validReducedFrame()
{
    return all((asuint(Projection)&0x7f800000u)!=0x7f800000u)&&Projection.x>=.05f&&Projection.x<=10.f&&Projection.y>Projection.x+.01f&&Projection.y<=1024.f&&Projection.y<=Projection.x*4096.f&&all(Projection.zw>=.05f)&&all(Projection.zw<=2.f)&&all((asuint(Metric)&0x7f800000u)!=0x7f800000u)&&
        Metric.x>=.05f&&Metric.x<=5.f&&Metric.y>=0.f&&Metric.y<=.25f&&
        asuint(Metric.z)>=0x00800000u&&asuint(Metric.z)<=0x3f800000u&&asuint(Metric.w)==0u&&
        all(ExtentKernel.xy>=1u)&&all(ExtentKernel.xy<=4096u)&&ExtentKernel.x*ExtentKernel.y<=262144u&&
        (ExtentKernel.z==4u||ExtentKernel.z==8u)&&ExtentKernel.w==2u;
}
bool reducedDepth(float d)
{
    uint raw=asuint(d);
    return (raw&0x7fffffffu)<0x3f800000u&&((raw&0x80000000u)==0u||raw==0x80000000u);
}
bool receiver(uint2 pixel,uint2 size,out float3 position,out float3 normal)
{
    position=0.f;normal=0.f;
    float d=DeviceDepth.Load(int3(pixel,0));float4 n=WorldNormal.Load(int3(pixel,0));
    if(!reducedDepth(d)||!validNormal(n))return false;
    precise float3 p=reconstruct(pixel,size,d,Projection);
    if(!all(isfinite(p))||dotOrdered(n.xyz,p)>=-.001f)return false;
    position=p;normal=n.xyz;return true;
}
float sameDepth(float z){return max(.025f,.02f*z);}
bool coherentRange(uint2 tile,uint2 size,out float4 range)
{
    uint2 edge=min(uint2(2u,2u),size-tile*2u);
    float count=float(edge.x*edge.y);
    range=DepthRange.Load(int3(tile,0));
    return all((asuint(range)&0x7f800000u)!=0x7f800000u)&&range.x>0.f&&range.y>=range.x&&
        range.z==count&&range.w==count&&range.y-range.x<=sameDepth(range.x);
}
bool rangeContains(float4 range,float z)
{
    // Same precise seed/gather reconstruction; small metric tolerance for SM5 arithmetic.
    float eps=max(.0001f,1e-5f*z);
    return z>=range.x-eps&&z<=range.y+eps;
}
bool qualifiedDimensions(uint2 size,uint2 halfSize)
{
    uint w,h;DeviceDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return false;
    WorldNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return false;
    DepthRange.GetDimensions(w,h);return all(uint2(w,h)==halfSize);
}
