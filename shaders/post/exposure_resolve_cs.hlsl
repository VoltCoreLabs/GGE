// Original GGE bounded reduction. One thread reads 1 KiB, once per frame (not per pixel).
Buffer<uint> MeterBins : register(t0);
Texture2D<float4> PreviousState : register(t1);
RWTexture2D<float4> NewState : register(u0);
cbuffer ExposureFrame : register(b0)
{
    float4 Range; // middle-gray key, min EV, max EV, reserved zero
    float4 Timing; // delta seconds, brighten half-life, darken half-life, reserved zero
};

float4 metered()
{
    if (!all(isfinite(Range)) || !all(isfinite(Timing)) || Range.w!=0.0 || Timing.w!=0.0 ||
        Range.x<0.01 || Range.x>1.0 || Range.y< -12.0 || Range.y>0.0 || Range.z<0.0 || Range.z>12.0 ||
        Timing.x<0.0 || Timing.x>0.5 || any(Timing.yz<0.01) || any(Timing.yz>16.0)) return 0.0;
    uint bins;MeterBins.GetDimensions(bins);if(bins!=256u) return 0.0;
    uint total=0;
    [loop] for(uint j=0;j<256;j++){
        const uint count=MeterBins[j];
        if(count>16777216u-total) return 0.0;
        total+=count;
    }
    if(total==0)return 0.0;
    // Remove floor(n/20) darkest and brightest valid samples, including partial end bins.
    const uint lo=total/20u, hi=total-lo;
    uint seen=0;float sum=0.0;
    [loop] for(uint i=0;i<256;i++){
        const uint end=seen+MeterBins[i];const uint from=max(lo,seen);const uint to=min(hi,end);
        if(to>from)sum+=float(to-from)*(-12.0+(float(i)+0.5)*(24.0/256.0));
        seen=end;
    }
    const float meanLog=sum/float(hi-lo);
    const float target=clamp(log2(Range.x)-meanLog,Range.y,Range.z);
    return float4(target,target,meanLog,float(total));
}

[numthreads(1,1,1)]
void CSReset()
{
    NewState[uint2(0,0)]=metered();
}

[numthreads(1,1,1)]
void CSAdapt()
{
    float4 next=metered();
    if(next.w>0.0){
        const float4 prev=PreviousState.Load(int3(0,0,0));
        // No fabricated previous exposure after a span without a valid measured population.
        if (all(isfinite(prev)) && prev.w>0.0 && prev.x>=Range.y && prev.x<=Range.z){
            const float halfLife=(next.y>prev.x)?Timing.y:Timing.z;
            const float weight=1.0-exp2(-Timing.x/halfLife);
            next.x=clamp(lerp(prev.x,next.y,weight),Range.y,Range.z);
        }
    }
    NewState[uint2(0,0)]=next;
}
