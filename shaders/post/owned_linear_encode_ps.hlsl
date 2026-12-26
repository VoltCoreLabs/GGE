// Explicit single final scene transfer, optional separately encoded owned HUD.
// Paired UINT validity export: 0 is an invalid transparent diagnostic, NOT
// a valid display or old/stale output. 1 only for actual qualified pixel.
Texture2D<float4> SceneDisplayLinear : register(t0);
Texture2D<float4> HudDisplay : register(t1);
struct DisplayResult
{
    float4 color : SV_Target0;
    uint validity : SV_Target1;
};
bool unitValue(float x)
{
    uint bits=asuint(x), magnitude=bits&0x7fffffffu;
    return ((bits&0x80000000u)==0u || magnitude==0u) && magnitude<=asuint(1.f);
}
bool validUnit(float4 p)
{
    return unitValue(p.x)&&unitValue(p.y)&&unitValue(p.z)&&unitValue(p.w);
}
DisplayResult invalidDisplay()
{
    DisplayResult r;
    r.color=0.f;
    r.validity=0u;
    return r;
}
DisplayResult validDisplay(float4 color)
{
    DisplayResult r;
    r.color=color;
    r.validity=1u;
    return r;
}
float srgb(float x)
{
    return x<=.0031308f ? 12.92f*x : 1.055f*pow(abs(x),1.f/2.4f)-.055f;
}
float3 encodeSrgb(float3 v)
{
    v=saturate(v);
    return float3(srgb(v.r),srgb(v.g),srgb(v.b));
}
float3 decodeHud(float3 v)
{
    return float3(v.x<=.04045f?v.x/12.92f:pow(abs((v.x+.055f)/1.055f),2.4f),
                  v.y<=.04045f?v.y/12.92f:pow(abs((v.y+.055f)/1.055f),2.4f),
                  v.z<=.04045f?v.z/12.92f:pow(abs((v.z+.055f)/1.055f),2.4f));
}
float alpha8(float a)
{
    return round(saturate(a)*255.f)/255.f;
}
bool validExtent(uint2 size,uint2 p)
{
    return all(size>0u)&&all(size<=4096u)&&size.x*size.y<=262144u&&all(p<size);
}
DisplayResult PSLinearEncode(float4 screen : SV_Position)
{
    uint w,h;
    SceneDisplayLinear.GetDimensions(w,h);
    uint2 p=uint2(screen.xy);
    if(!validExtent(uint2(w,h),p))return invalidDisplay();
    float4 scene=SceneDisplayLinear.Load(int3(p,0));
    if(!validUnit(scene))return invalidDisplay();
    return validDisplay(float4(encodeSrgb(scene.rgb),alpha8(scene.a)));
}
DisplayResult PSLinearHudEncode(float4 screen : SV_Position)
{
    uint w,h,hw,hh;
    SceneDisplayLinear.GetDimensions(w,h);
    HudDisplay.GetDimensions(hw,hh);
    uint2 p=uint2(screen.xy);
    if(w!=hw||h!=hh||!validExtent(uint2(w,h),p))return invalidDisplay();
    float4 scene=SceneDisplayLinear.Load(int3(p,0));
    float4 hud=HudDisplay.Load(int3(p,0));
    // Invalid current scene remains invalid even if opaque HUD exists.
    if(!validUnit(scene)||!validUnit(hud))return invalidDisplay();
    // Alpha-zero HUD keeps hidden scene RGB, encoded exactly once. Opaque
    // HUD or a transparent scene copies the actual already encoded HUD code.
    if(hud.a==0.f)return validDisplay(float4(encodeSrgb(scene.rgb),alpha8(scene.a)));
    if(hud.a==1.f||scene.a==0.f)return validDisplay(hud);
    precise float keep=scene.a*(1.f-hud.a);
    precise float alpha=hud.a+keep;
    // Scene is already display-LINEAR, not encoded. Only decode the HUD and
    // encode the combined straight-alpha display-linear light once.
    float3 rgb=(scene.rgb*keep+decodeHud(hud.rgb)*hud.a)/alpha;
    return validDisplay(float4(encodeSrgb(rgb),alpha8(alpha)));
}
