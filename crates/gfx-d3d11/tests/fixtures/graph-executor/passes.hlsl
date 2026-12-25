// Original GGE, MIT. Test-only owned graph witness; not a product effect.
Texture2D<float4> Source : register(t0);
Texture2D<float4> Prior : register(t1);
RWTexture2D<float4> A : register(u0);
RWTexture2D<float4> B : register(u1);
RWTexture2D<float4> C : register(u2);

[numthreads(4,4,1)]
void CSAdd(uint3 tid : SV_DispatchThreadID) {
    uint w, h; A.GetDimensions(w,h);
    if (tid.x >= w || tid.y >= h) return;
    A[tid.xy] = Source.Load(int3(tid.xy,0)) + float4(1,2,3,0);
}
void publish(uint2 xy, float4 value) {
    A[xy] = value + float4(10,0,0,0);
    B[xy] = value + float4(0,20,0,0);
    C[xy] = value + float4(0,0,30,0);
}
[numthreads(4,4,1)]
void CSCold(uint3 tid : SV_DispatchThreadID) {
    uint w, h; A.GetDimensions(w,h);
    if (tid.x >= w || tid.y >= h) return;
    publish(tid.xy, Source.Load(int3(tid.xy,0)));
}
[numthreads(4,4,1)]
void CSWarm(uint3 tid : SV_DispatchThreadID) {
    uint w, h; A.GetDimensions(w,h);
    if (tid.x >= w || tid.y >= h) return;
    float4 value = Source.Load(int3(tid.xy,0));
    value.rgb += Prior.Load(int3(tid.xy,0)).rgb;
    publish(tid.xy, value);
}
[numthreads(4,4,1)]
void CSHostSentinel(uint3 tid : SV_DispatchThreadID) {
    uint w, h; A.GetDimensions(w,h);
    if (tid.x >= w || tid.y >= h) return;
    A[tid.xy] = float4(19,23,29,1); // Must never execute during fixture graph dispatch.
}

[numthreads(4,4,1)]
void CSDepth(uint3 tid : SV_DispatchThreadID) {
    uint w, h; A.GetDimensions(w,h);
    if (tid.x >= w || tid.y >= h) return;
    float d = Source.Load(int3(tid.xy,0)).r;
    A[tid.xy] = float4(d,d,d,1);
}

struct ScreenVary {
    float4 position : SV_Position;
    nointerpolation float stamp : TEXCOORD0;
};
float4 fullscreenPosition(uint vid) {
    float2 xy = vid == 0 ? float2(-1,-1) : (vid == 1 ? float2(-1,3) : float2(3,-1));
    return float4(xy,0.5,1);
}
ScreenVary VSStamp(uint vid : SV_VertexID) {
    ScreenVary o;
    o.position = fullscreenPosition(vid);
    o.stamp = Source.Load(int3(0,0,0)).r;
    return o;
}
ScreenVary VSFull(uint vid : SV_VertexID) {
    ScreenVary o;
    o.position = fullscreenPosition(vid);
    o.stamp = 0;
    return o;
}
struct ColorDepth {
    float4 color : SV_Target0;
    float depth : SV_Depth;
};
ColorDepth PSColorDepth(ScreenVary v) {
    int2 xy = int2(v.position.xy);
    ColorDepth o;
    o.color = Source.Load(int3(xy,0)) + float4(v.stamp,0,0,0);
    o.depth = 0.25;
    return o;
}
struct TwoColors {
    float4 a : SV_Target0;
    float4 b : SV_Target1;
};
TwoColors PSDepthMix(ScreenVary v) {
    int2 xy = int2(v.position.xy);
    float depth = Prior.Load(int3(xy,0)).r;
    TwoColors o;
    o.a = Source.Load(int3(xy,0)) + float4(depth,depth,depth,0);
    o.b = o.a + float4(1,0,0,0);
    return o;
}
[numthreads(4,4,1)]
void CSCombine(uint3 tid : SV_DispatchThreadID) {
    uint w, h; A.GetDimensions(w,h);
    if (tid.x >= w || tid.y >= h) return;
    float4 value = Source.Load(int3(tid.xy,0));
    value.rgb += Prior.Load(int3(tid.xy,0)).rgb;
    A[tid.xy] = value;
}
