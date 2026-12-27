// Original GGE, MIT. Bounded current display-linear pre-HUD defocus proxy.
// No HDR bokeh, temporal color, hidden surfaces or inferred game camera.
cbuffer DofFrame : register(b0)
{
    float4 Projection; // near, far, tan half FOV x/y
    float4 Optics; // focus metres, aperture proxy pixels*metres, max radius pixels, zero
    uint4 Extent; // width, height, zero, zero
};
Texture2D<float4> LinearSource : register(t0);
Texture2D<float> DeviceDepth : register(t1);
RWTexture2D<float4> Composite : register(u0);

bool rawBound(float v,float upper)
{
    uint b=asuint(v),m=b&0x7fffffffu;
    return ((b&0x80000000u)==0u||m==0u)&&m<=asuint(upper);
}
bool validColor(float4 c)
{
    return rawBound(c.x,1.f)&&rawBound(c.y,1.f)&&rawBound(c.z,1.f)&&rawBound(c.w,1.f);
}
bool validDepth(float d){return rawBound(d,1.f)&&(asuint(d)&0x7fffffffu)<asuint(1.f);}
bool validControls()
{
    return all(isfinite(Projection))&&Projection.x>=.05f&&Projection.x<=10.f&&Projection.y>Projection.x+.01f&&
        Projection.y<=1024.f&&Projection.y/Projection.x<=4096.f&&all(Projection.zw>=.05f)&&all(Projection.zw<=2.f)&&
        all(isfinite(Optics))&&Optics.x>=Projection.x&&Optics.x<=Projection.y&&
        asuint(Optics.y)>=0x00800000u&&asuint(Optics.y)<=asuint(128.f)&&
        Optics.z>=1.f&&Optics.z<=6.f&&Optics.z==floor(Optics.z)&&asuint(Optics.w)==0u;
}
float metricZ(float d)
{
    precise float ratio=Projection.x/Projection.y;
    precise float z=Projection.x/(1.f-d*(1.f-ratio));
    return z;
}
float signedCoc(float z)
{
    precise float inv=1.f/z-1.f/Optics.x;
    precise float coc=Optics.y*inv;
    return clamp(coc,-Optics.z,Optics.z);
}
bool coherent(float cz,float cc,float z,float coc)
{
    // Actual same-side metric depth/coherent defocus only. Symmetric bounds.
    return cc*coc>0.f&&abs(z-cz)<=max(.04f,.08f*min(z,cz))&&
        abs(coc-cc)<=max(.5f,.2f*min(abs(coc),abs(cc)));
}
bool depthAt(int2 q,float cz,float cc,out float coc)
{
    coc=0.f;
    float d=DeviceDepth.Load(int3(q,0));
    if(!validDepth(d))return false;
    float z=metricZ(d);
    if(!isfinite(z)||z<Projection.x||z>Projection.y)return false;
    coc=signedCoc(z);
    return coherent(cz,cc,z,coc);
}
static const int2 Directions[8]={int2(1,0),int2(-1,0),int2(0,1),int2(0,-1),
    int2(1,1),int2(-1,1),int2(1,-1),int2(-1,-1)};
uint radialStep(uint ring,bool diagonal)
{
    return diagonal?uint(floor(float(ring)*.70710677f)):ring;
}
[numthreads(8,8,1)]
void CSDepthOfField(uint3 id:SV_DispatchThreadID)
{
    uint2 size=Extent.xy;
    if(any(size<1u)||any(size>4096u)||size.x*size.y>262144u||any(id.xy>=size))return;
    uint w,h;LinearSource.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    DeviceDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    Composite.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 center=LinearSource.Load(int3(id.xy,0));
    if(!validColor(center)){Composite[id.xy]=0.f;return;}
    Composite[id.xy]=asfloat(asuint(center));
    if(any(Extent.zw!=0u)||!validControls()||(asuint(center.a)&0x7fffffffu)<0x00800000u)return;
    float d=DeviceDepth.Load(int3(id.xy,0));
    if(!validDepth(d))return; // exact sky/malformed/no hit
    float cz=metricZ(d);
    if(!isfinite(cz)||cz<Projection.x||cz>Projection.y)return;
    float cc=signedCoc(cz),radius=abs(cc);
    if(radius<1.f)return;
    uint outer=uint(floor(radius));
    float3 difference=0.f,lo=center.rgb,hi=center.rgb;
    float total=1.f;uint3 changed=0u;uint accepted=0u;
    [unroll] for(uint ringIndex=0u;ringIndex<2u;++ringIndex)
    {
        uint ring=ringIndex==0u?outer:outer/2u;
        if(ring==0u)continue;
        [unroll] for(uint k=0u;k<8u;++k)
        {
            bool diagonal=k>=4u;
            uint steps=radialStep(ring,diagonal);
            // No rounded duplicate between the two rings, no zero or clamped tap.
            if(steps==0u||(ringIndex!=0u&&steps==radialStep(outer,diagonal)))continue;
            int2 direction=Directions[k],offset=direction*int(steps),p=int2(id.xy)+offset;
            if(any(p<0)||any(p>=int2(size)))continue;
            float distance=sqrt(float(offset.x*offset.x+offset.y*offset.y));
            if(distance>radius)continue;
            float nc=0.f;
            if(!depthAt(p,cz,cc,nc)||distance>abs(nc))continue;
            // Conservative discrete supercover along the exact axial/diagonal
            // ray footprint. Refuse thin intervening depth discontinuities;
            // no claim about geometry between actual sampled pixels.
            bool clear=true;
            [loop] for(uint j=1u;j<=6u;++j)
            {
                if(j>steps)break;
                int2 q=int2(id.xy)+direction*int(j);float ignored;
                if(j<steps&&!depthAt(q,cz,cc,ignored)){clear=false;break;}
                if(diagonal)
                {
                    if(!depthAt(q-int2(direction.x,0),cz,cc,ignored)||
                       !depthAt(q-int2(0,direction.y),cz,cc,ignored)){clear=false;break;}
                }
            }
            if(!clear)continue;
            float4 color=LinearSource.Load(int3(p,0));
            if(!validColor(color)||asuint(color.a)!=asuint(center.a))continue;
            float weight=(1.f-distance/(radius+1.f))*(1.f-distance/(abs(nc)+1.f));
            if(!(weight>0.f))continue;
            precise float3 delta=color.rgb-center.rgb;
            difference+=delta*weight;total+=weight;accepted++;
            lo=min(lo,color.rgb);hi=max(hi,color.rgb);
            changed|=asuint(color.rgb)^asuint(center.rgb);
        }
    }
    if(accepted==0u||all(changed==0u))return;
    float3 filtered=clamp(center.rgb+difference/total,lo,hi);
    uint4 result=asuint(center);
    [unroll] for(uint k=0u;k<3u;++k)
        if(changed[k]!=0u&&filtered[k]!=center[k])result[k]=asuint(filtered[k]);
    Composite[id.xy]=asfloat(result);
}
