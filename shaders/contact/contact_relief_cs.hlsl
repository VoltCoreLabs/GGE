// Original GGE, MIT. Explicit current tangent-plane opaque heightfield
// micro-shadow proxy. No inferred normal-map height or displaced geometry.
#include "contact_common.hlsli"
cbuffer ReliefFrame : register(b0)
{
    float4 Projection;
    float4 LightStrength; // explicit world to-light and strength
    float4 ReliefMetric; // reach, height scale, U/V cell metres
    float4 BiasReserved; // metres, reserved zero
    uint4 ExtentChart; // current width/height, separate authored atlas width/height
};
Texture2D<float4> LinearBase : register(t0);
Texture2D<float4> OwnedDirect : register(t1);
Texture2D<float> DeviceDepth : register(t2);
Texture2D<float4> WorldNormal : register(t3);
Texture2D<float4> ReceiverMask : register(t4);
Texture2D<float4> WorldTangent : register(t5); // known right-handed chart U
Texture2D<float4> ChartCoordinate : register(t6); // actual continuous cell UV, region, valid
Texture2D<float4> HeightAtlas : register(t7); // opaque column top, exact region, valid, reserved
RWTexture2D<float4> Composite : register(u0);
RWTexture2D<float4> ReliefDiagnostic : register(u1); // traversed positive-width cells, hit t, visibility, accepted
bool normalOrZero(float x)
{
    uint mag=asuint(x)&0x7fffffffu;
    return mag==0u||mag>=0x00800000u;
}
bool positiveBound(float x,float upper)
{
    uint b=asuint(x),m=b&0x7fffffffu;
    return ((b&0x80000000u)==0u||m==0u)&&m<=asuint(upper)&&normalOrZero(x);
}
bool normalDirection(float3 v)
{
    return all(isfinite(v))&&all(abs(v)<=1.f)&&normalOrZero(v.x)&&normalOrZero(v.y)&&normalOrZero(v.z)&&
        abs(orderedDot(v,v)-1.f)<=1.e-4f;
}
bool rowRegion(float region)
{
    return positiveBound(region,65535.f)&&region>=1.f&&asuint(region)==asuint(float(uint(region)));
}
bool cellValid(float4 row,float region)
{
    return positiveBound(row.x,1.f)&&rowRegion(row.y)&&asuint(row.y)==asuint(region)&&rawOne(row.z)&&rawZero(row.w);
}
bool controlsValid()
{
    return projectionValid(Projection)&&normalDirection(LightStrength.xyz)&&positiveBound(LightStrength.w,1.f)&&
        LightStrength.w>=MinPositiveNormal&&all(isfinite(ReliefMetric))&&
        ReliefMetric.x>=.005f&&ReliefMetric.x<=.2f&&ReliefMetric.y>=.001f&&ReliefMetric.y<=.05f&&
        all(ReliefMetric.zw>=.001f)&&all(ReliefMetric.zw<=.05f)&&isfinite(BiasReserved.x)&&
        BiasReserved.x>=.0001f&&BiasReserved.x<=.005f&&BiasReserved.x<ReliefMetric.y&&
        all((asuint(BiasReserved.yzw)&0x7fffffffu)==0u)&&all(ExtentChart.zw>=2u)&&all(ExtentChart.zw<=256u);
}
float3 unitVector(float3 v)
{
    precise float3 q=v/sqrt(orderedDot(v,v));return q;
}
// Compare relevant metre crossing before division, even for an extremely
// small nonzero normal axis. Irrelevant crossings use finite reach+1.
void axisState(float coord,float axis,float cell,float reach,out int stepSign,out float next,out float delta)
{
    stepSign=0;next=reach+1.f;delta=reach+1.f;
    float mag=abs(axis);
    if(mag<MinPositiveNormal)return;
    stepSign=axis>0.f?1:-1;
    precise float f=coord-floor(coord);
    precise float dist=(axis>0.f?1.f-f:f)*cell;
    precise float available=reach*mag;
    if(dist<=available)next=dist/mag;
    if(cell<=available)delta=cell/mag;
}
// Only positive-width real same-region cells may establish a blocker.
// Exact corner ties advance both axes; a cell touched only at a corner
// does not establish a height or an inferred boundary.
bool traceRelief(float2 coord,float region,float3 local,float startHeight,out uint visited,out float hit)
{
    visited=0u;hit=0.f;
    int2 cell=int2(floor(coord));
    int sx,sy;
    float tx,ty,dx,dy;
    axisState(coord.x,local.x,ReliefMetric.z,ReliefMetric.x,sx,tx,dx);
    axisState(coord.y,local.y,ReliefMetric.w,ReliefMetric.x,sy,ty,dy);
    if(!all(isfinite(float4(tx,ty,dx,dy))))return false;
    [loop] for(uint j=0u;j<16u;++j)
    {
        float entry=min(tx,ty);
        if(entry>=ReliefMetric.x)return false;
        bool stepX=tx<=ty,stepY=ty<=tx;
        if(stepX)
        {
            if(sx==0)return false;
            cell.x+=sx;
            float next=dx>ReliefMetric.x?ReliefMetric.x+1.f:tx+dx;
            if(!isfinite(next)||next<=tx)return false;
            tx=next;
        }
        if(stepY)
        {
            if(sy==0)return false;
            cell.y+=sy;
            float next=dy>ReliefMetric.x?ReliefMetric.x+1.f:ty+dy;
            if(!isfinite(next)||next<=ty)return false;
            ty=next;
        }
        float leave=min(ReliefMetric.x,min(tx,ty));
        if(!isfinite(entry)||!isfinite(leave)||entry<0.f||leave<=entry)return false;
        if(any(cell<0)||any(cell>=int2(ExtentChart.zw)))return false;
        // Count actual traversed-cell loads, not the starting receiver read.
        float4 row=HeightAtlas.Load(int3(cell,0));visited++;
        if(!cellValid(row,region))return false;
        precise float width=leave-entry;
        // Tiny known intervals still require the region/authority check
        // above, but cannot produce a boundary-only blocker.
        if(width<.00001f||entry<.0001f)continue;
        precise float probe=entry+min(width*.5f,.00001f);
        if(!isfinite(probe)||probe<=entry||probe>=leave||probe>ReliefMetric.x)return false;
        precise float rayTop=(startHeight+BiasReserved.x)+probe*local.z;
        precise float cellTop=row.x*ReliefMetric.y;
        if(cellTop>rayTop+.00001f){hit=probe;return true;}
    }
    return false;
}
uint shadeLane(uint rawBase,float direct,float visibility)
{
    if(rawZero(direct))return rawBase;
    float base=asfloat(rawBase);
    // Retain represented independent residual rather than subtracting a
    // nearly full direct contribution from an already rounded total.
    precise float residual=max(0.f,base-direct);
    precise float retained=direct*visibility;
    precise float composed=residual+retained;
    float next=clamp(composed,residual,base);
    return next<base?asuint(next):rawBase;
}
[numthreads(8,8,1)]
void CSContactRelief(uint3 id:SV_DispatchThreadID)
{
    uint2 size=ExtentChart.xy;if(!extentValid(size)||any(id.xy>=size))return;
    uint w,h;
    LinearBase.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    OwnedDirect.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    DeviceDepth.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    WorldNormal.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ReceiverMask.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    WorldTangent.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ChartCoordinate.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    HeightAtlas.GetDimensions(w,h);if(any(uint2(w,h)!=ExtentChart.zw))return;
    Composite.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    ReliefDiagnostic.GetDimensions(w,h);if(any(uint2(w,h)!=size))return;
    float4 c=LinearBase.Load(int3(id.xy,0));uint4 raw=asuint(c);
    Composite[id.xy]=baseValid(c)?asfloat(raw):0.f;ReliefDiagnostic[id.xy]=0.f;
    if(!controlsValid())return;
    float4 d=OwnedDirect.Load(int3(id.xy,0)),n=WorldNormal.Load(int3(id.xy,0));
    float4 m=ReceiverMask.Load(int3(id.xy,0)),t=WorldTangent.Load(int3(id.xy,0));
    float4 q=ChartCoordinate.Load(int3(id.xy,0));
    float z=DeviceDepth.Load(int3(id.xy,0));
    if(!directValid(c,d)||!any(d.rgb>=MinPositiveNormal)||!depthValid(z)||
       !rawOne(m.x)||!rawZero(m.y)||!rawOne(m.z)||!rawZero(m.w)||
       !rawOne(n.w)||!rawOne(t.w)||!normalDirection(n.xyz)||!normalDirection(t.xyz)||
       abs(orderedDot(n.xyz,t.xyz))>1.e-4f||!rawOne(q.w)||!rowRegion(q.z)||
       !positiveBound(q.x,float(ExtentChart.z))||!positiveBound(q.y,float(ExtentChart.w))||
       any(q.xy>=float2(ExtentChart.zw)))return;
    precise float3 receiverPosition=reconstruct(id.xy,size,z,Projection);
    precise float3 N=unitVector(n.xyz);
    if(orderedDot(N,receiverPosition)>=-.001f)return;
    precise float3 T=unitVector(t.xyz-N*orderedDot(N,t.xyz));
    precise float3 B=unitVector(cross(N,T)); // explicit right-handed V
    precise float3 L=unitVector(LightStrength.xyz);
    float3 local=float3(orderedDot(L,T),orderedDot(L,B),orderedDot(L,N));
    if(!all(isfinite(local))||local.z<=.05f)return;
    float4 own=HeightAtlas.Load(int3(int2(floor(q.xy)),0));
    if(!cellValid(own,q.z))return;
    float startHeight=own.x*ReliefMetric.y;
    uint visited;float probe;
    bool accepted=traceRelief(q.xy,q.z,local,startHeight,visited,probe);
    float visibility=1.f;
    if(accepted)
    {
        precise float radial=saturate(1.f-probe/ReliefMetric.x);
        precise float dark=LightStrength.w*radial*radial;
        visibility=1.f-dark;
        accepted=visibility<1.f;
    }
    ReliefDiagnostic[id.xy]=float4(float(visited),accepted?probe:0.f,accepted?visibility:1.f,accepted?1.f:0.f);
    if(!accepted)return;
    Composite[id.xy]=asfloat(uint4(shadeLane(raw.x,d.x,visibility),shadeLane(raw.y,d.y,visibility),
        shadeLane(raw.z,d.z,visibility),raw.w));
}
