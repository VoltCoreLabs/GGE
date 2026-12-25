// Original GGE, MIT. Deterministic bounded metric screen-space ambient occlusion reference.
// NOT a GTA adapter. Native D32 forward depth + validated world normals; world/view axes fixed.
#include "ao_common.hlsli"
cbuffer AoFrame : register(b0)
{
    float4 Projection; // near, far, tan half-FOV X/Y; conventional D3D LESS depth
    float4 Metric; // radius metres, angular bias, user strength, reserved zero
    uint4 ExtentKernel; // xy extent, z directions 4/8, w rings 2/4
};
Texture2D<float> DeviceDepth : register(t0);
Texture2D<float4> WorldNormal : register(t1);
RWTexture2D<float4> FreshAo : register(u0); // visibility, accepted taps, valid receiver, reserved
RWTexture2D<float4> ViewPosition : register(u1); // metric view-space XYZ + valid receiver
static const float2 Dir[8]={float2(1,0),float2(0,1),float2(-1,0),float2(0,-1),
                            float2(.70710678f,.70710678f),float2(-.70710678f,.70710678f),
                            float2(-.70710678f,-.70710678f),float2(.70710678f,-.70710678f)};
bool validFrame()
{
    return validProjection(Projection)&&all(isfinite(Metric))&&Metric.x>=.05f&&Metric.x<=5.f&&
        Metric.y>=0.f&&Metric.y<=.25f&&Metric.z>=0.f&&Metric.z<=1.f&&Metric.w==0.f&&
        all(ExtentKernel.xy>=1u)&&all(ExtentKernel.xy<=4096u)&&ExtentKernel.x*ExtentKernel.y<=262144u&&
        ((ExtentKernel.z==4u&&ExtentKernel.w==2u)||(ExtentKernel.z==8u&&(ExtentKernel.w==2u||ExtentKernel.w==4u)));
}
[numthreads(8,8,1)]
void CSAoReconstruct(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentKernel.xy;
    if(any(id.xy>=size))return;
    uint w,h;DeviceDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    WorldNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    FreshAo.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ViewPosition.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    FreshAo[id.xy]=float4(1,0,0,0);ViewPosition[id.xy]=0.f;
    if(!validFrame())return;
    float depth=DeviceDepth.Load(int3(id.xy,0));float4 normal=WorldNormal.Load(int3(id.xy,0));
    if(!validDepth(depth)||!validNormal(normal))return;
    precise float3 center=reconstruct(id.xy,size,depth,Projection);
    if(!all(isfinite(center))||dotOrdered(normal.xyz,center)>=-.001f)return;
    ViewPosition[id.xy]=float4(center,1.f);
    // Fractional metric disk projected to screen at the receiver's actual view depth. Each
    // quadrature tap has a fixed weight even near silhouettes, screen edges or missing data.
    // Subpixel taps rounding to the center are skipped; repeated rounded taps are still
    // bounded by the fixed denominator. No per-frame random rotation or temporal noise.
    precise float z=metricZ(depth,Projection);
    precise float2 footprint=(Metric.x*float2(size))/(2.f*Projection.zw*z);
    float sum=0.f;uint support=0u;
    [loop] for(uint dir=0u;dir<8u;++dir)
    {
        if(dir>=ExtentKernel.z)break;
        [loop] for(uint ring=1u;ring<=4u;++ring)
        {
            if(ring>ExtentKernel.w)break;
            precise float fraction=float(ring)/float(ExtentKernel.w+1u);
            precise float2 displacement=(footprint*Dir[dir])*fraction;
            int2 offset=int2(round(displacement));
            if(all(offset==0))continue;
            int2 q=int2(id.xy)+offset;
            if(any(q<0)||any(q>=int2(size)))continue;
            float d=DeviceDepth.Load(int3(q,0));float4 n=WorldNormal.Load(int3(q,0));
            if(!validDepth(d)||!validNormal(n))continue;
            precise float3 p=reconstruct(uint2(q),size,d,Projection);precise float3 delta=p-center;
            precise float len2=dotOrdered(delta,delta);
            // Avoid false AO across unrelated silhouettes and far occluders. All distances
            // are metres, not differences of nonlinear device depth. No invented offscreen samples.
            if(!isfinite(len2)||len2<=1e-8f||len2>=Metric.x*Metric.x||abs(delta.z)>Metric.x*.75f)continue;
            float len=sqrt(len2);float cosine=dot(normal.xyz,delta)/len;
            float angular=saturate((cosine-Metric.y)/(1.f-Metric.y));
            float radial=saturate(1.f-len/Metric.x);
            sum+=angular*radial*radial;support++;
        }
    }
    const float visibility=1.f-.65f*saturate(3.f*Metric.z*sum/float(ExtentKernel.z*ExtentKernel.w));
    FreshAo[id.xy]=float4(clamp(visibility,MinVisibility,1.f),float(support),1.f,0.f);
}
