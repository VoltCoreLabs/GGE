// Original GGE, MIT. Separate display-referred HUD composition in the owned lab only.
// Both display inputs are already sRGB-encoded RGBA8 UNORM bytes, NOT sRGB views; the output is
// distinct RGBA8 UNORM. Explicit decode -> straight-alpha source-over in display-linear
// light -> one encode. Opaque/transparent endpoints copy their exact source codes.
Texture2D<float4> SceneDisplay : register(t0);
Texture2D<float4> HudDisplay : register(t1);
// Validity only: do not use EV or HDR channels in HUD color math. Prevent publishing a
// stale SDR texel when the original exposure producer discarded an invalid current sample.
Texture2D<float4> ResolvedExposure : register(t2);
Texture2D<float4> CurrentHdr : register(t3);
float3 decodeSrgb(float3 v)
{
    return float3(v.x<=.04045f?v.x/12.92f:pow(abs((v.x+.055f)/1.055f),2.4f),
                  v.y<=.04045f?v.y/12.92f:pow(abs((v.y+.055f)/1.055f),2.4f),
                  v.z<=.04045f?v.z/12.92f:pow(abs((v.z+.055f)/1.055f),2.4f));
}
float3 encodeSrgb(float3 v)
{
    v=saturate(v);
    return float3(v.x<=.0031308f?12.92f*v.x:1.055f*pow(abs(v.x),1.f/2.4f)-.055f,
                  v.y<=.0031308f?12.92f*v.y:1.055f*pow(abs(v.y),1.f/2.4f)-.055f,
                  v.z<=.0031308f?12.92f*v.z:1.055f*pow(abs(v.z),1.f/2.4f)-.055f);
}
float4 PSOwnedHudComposite(float4 screen:SV_Position):SV_Target0
{
    uint w,h,hw,hh,mw,mh,rw,rh;
    SceneDisplay.GetDimensions(w,h);HudDisplay.GetDimensions(hw,hh);
    ResolvedExposure.GetDimensions(mw,mh);CurrentHdr.GetDimensions(rw,rh);
    uint2 p=uint2(screen.xy);
    if(w!=hw||h!=hh||w!=rw||h!=rh||mw!=1u||mh!=1u||w==0u||h==0u||w>4096u||h>4096u||any(p>=uint2(w,h))) discard;
    float4 meter=ResolvedExposure.Load(int3(0,0,0));
    float4 hdr=CurrentHdr.Load(int3(p,0));
    if(!all(isfinite(meter))||meter.w<=0.f||meter.w>float(w*h)||meter.w!=floor(meter.w)||any(abs(meter.xyz)>12.f)||
       !all(isfinite(hdr))||any(hdr.rgb<0.f)||hdr.a<0.f||hdr.a>1.f) discard;
    float4 scene=SceneDisplay.Load(int3(p,0));
    float4 hud=HudDisplay.Load(int3(p,0));
    // No repeated transfer on endpoint pixels (including hidden scene RGB when HUD=0).
    if(hud.a==0.f) return scene;
    if(hud.a==1.f||scene.a==0.f) return hud;
    const float keep=scene.a*(1.f-hud.a);
    const float alpha=hud.a+keep;
    const float3 rgb=(decodeSrgb(hud.rgb)*hud.a+decodeSrgb(scene.rgb)*keep)/alpha;
    // Explicit nearest-even representable UNORM code; no transfer applied to alpha.
    const float alpha8=round(saturate(alpha)*255.f)/255.f;
    return float4(encodeSrgb(rgb),alpha8);
}
