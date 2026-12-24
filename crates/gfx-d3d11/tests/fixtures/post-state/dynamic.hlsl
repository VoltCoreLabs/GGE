// GGE-owned shader-model-5 negative-path fixture. Used only to verify that two
// native dynamic class-instance bindings survive a scoped state transition.
interface IStep { float4 apply(float4 v); };
class IdentityStep : IStep { float4 apply(float4 v) { return v; } };
class OffsetStep : IStep { float4 apply(float4 v) { return v + float4(.125, 0, 0, 0); } };
IStep firstStep;
IStep secondStep;
float4 VSMain(float4 p : POSITION) : SV_Position { return secondStep.apply(firstStep.apply(p)); }
float4 PSMain(float4 p : SV_Position) : SV_Target { return secondStep.apply(firstStep.apply(p)); }
