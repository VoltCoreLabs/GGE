// Original GGE test-only SM5 shaders. The native test compiles these with D3DCompile
// from the Windows test host; the renderer never requires a runtime compiler.
struct V { float4 position : SV_Position; };
[maxvertexcount(3)]
void GSMain(triangle V input[3], inout TriangleStream<V> stream) {
    stream.Append(input[0]); stream.Append(input[1]); stream.Append(input[2]);
    stream.RestartStrip();
}
struct CP { float4 position : POSITION; };
struct PatchData { float edges[3] : SV_TessFactor; float inside : SV_InsideTessFactor; };
PatchData Patch(InputPatch<CP, 3> input) {
    PatchData p;
    p.edges[0] = 1.0; p.edges[1] = 1.0; p.edges[2] = 1.0; p.inside = 1.0;
    return p;
}
[domain("tri")]
[partitioning("integer")]
[outputtopology("triangle_cw")]
[outputcontrolpoints(3)]
[patchconstantfunc("Patch")]
CP HSMain(InputPatch<CP, 3> input, uint id : SV_OutputControlPointID) { return input[id]; }
[domain("tri")]
V DSMain(PatchData patch, float3 bary : SV_DomainLocation, const OutputPatch<CP, 3> input) {
    V v;
    v.position = bary.x * input[0].position + bary.y * input[1].position + bary.z * input[2].position;
    return v;
}
RWStructuredBuffer<uint> destination : register(u5);
[numthreads(1, 1, 1)]
void CSMain(uint3 id : SV_DispatchThreadID) { destination[0] = 0x13572468u; }
[numthreads(1, 1, 1)]
void CSOld(uint3 id : SV_DispatchThreadID) { }
RWStructuredBuffer<uint> destinationHigh : register(u7);
[numthreads(1, 1, 1)]
void CSHigh(uint3 id : SV_DispatchThreadID) { destinationHigh[0] = 0x24681357u; }
