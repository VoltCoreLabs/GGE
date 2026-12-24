use super::{pipeline::*, sdr_support::*};
use gge_shader_pack::exposure::{Mode, Settings};
use windows::Win32::Graphics::Direct3D11::*;
/// Copy a frame result on GPU, before the next ping-pong overwrite. Never invoked by submit.
pub fn snapshot(g: &Gpu, t: &ID3D11Texture2D) -> R<ID3D11Texture2D> {
    let d = D3D11_TEXTURE2D_DESC {
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: 0,
        CPUAccessFlags: 0,
        MiscFlags: 0,
        ..Gpu::desc(t)
    };
    let mut c = None;
    // SAFETY: dedicated validation copy, same format, extent and subresources.
    unsafe { g.device.CreateTexture2D(&d, None, Some(&mut c))? };
    let c = take(c, "result snapshot")?;
    unsafe { g.ctx.CopyResource(&c, t) };
    Ok(c)
}
pub fn state_values(g: &Gpu, t: &ID3D11Texture2D) -> R<[f32; 4]> {
    let d = Gpu::desc(t);
    if (d.Width, d.Height, d.Format) != (1, 1, HDR) {
        return Err("unexpected state texture".into());
    }
    let d = D3D11_TEXTURE2D_DESC {
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        ..d
    };
    let mut s = None;
    let mut m = Default::default();
    // SAFETY: single 16-byte texel; staging stays mapped only until the immediate copy completes.
    unsafe { g.device.CreateTexture2D(&d, None, Some(&mut s))? };
    let s = take(s, "state staging")?;
    unsafe {
        g.ctx.CopyResource(&s, t);
        g.ctx.Map(&s, 0, D3D11_MAP_READ, 0, Some(&mut m))?
    };
    let read = if !m.pData.is_null() && m.RowPitch >= 16 {
        Some(unsafe { m.pData.cast::<[f32; 4]>().read_unaligned() })
    } else {
        None
    };
    unsafe { g.ctx.Unmap(&s, 0) };
    take(read, "valid state map")
}
pub fn hist_values(g: &Gpu, src: &ID3D11Buffer) -> R<[u32; 256]> {
    let d = D3D11_BUFFER_DESC {
        ByteWidth: 1024,
        Usage: D3D11_USAGE_STAGING,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        ..Default::default()
    };
    let mut s = None;
    // SAFETY: capture exactly the fixed typed frame histogram into a same-length staging buffer.
    unsafe { g.device.CreateBuffer(&d, None, Some(&mut s))? };
    let s = take(s, "meter staging")?;
    let mut m = Default::default();
    unsafe {
        g.ctx.CopyResource(&s, src);
        g.ctx.Map(&s, 0, D3D11_MAP_READ, 0, Some(&mut m))?
    };
    let vals = if m.pData.is_null() {
        None
    } else {
        Some(unsafe { m.pData.cast::<[u32; 256]>().read_unaligned() })
    };
    unsafe { g.ctx.Unmap(&s, 0) };
    take(vals, "valid histogram map")
}
/// Independent oracle sorts one bin-center per contributing sample, not the shader's CDF reducer.
pub fn oracle(
    pixels: &[[f32; 4]],
    s: Settings,
    previous: Option<[f64; 4]>,
    mode: Mode,
) -> ([f64; 4], [u32; 256]) {
    let mut evs = Vec::new();
    let mut bins = [0u32; 256];
    for p in pixels {
        if !p.iter().all(|v| v.is_finite())
            || p[..3].iter().any(|v| *v < 0.)
            || !(0.0 < p[3] && p[3] <= 1.)
        {
            continue;
        }
        let y = 0.2126 * f64::from(p[0]) + 0.7152 * f64::from(p[1]) + 0.0722 * f64::from(p[2]);
        let log = if y <= 0. {
            -12.
        } else {
            y.log2().clamp(-12., 12.)
        };
        let b = (((log + 12.) * 256. / 24.).floor() as usize).min(255);
        bins[b] += 1;
        evs.push(-12. + (b as f64 + 0.5) * 24. / 256.);
    }
    let count = evs.len();
    if count == 0 {
        return ([0.; 4], bins);
    }
    evs.sort_by(f64::total_cmp);
    let trim = count / 20;
    let mid = &evs[trim..count - trim];
    let mean = mid.iter().sum::<f64>() / mid.len() as f64;
    let target = (f64::from(s.middle_gray).log2() - mean).clamp(s.min_ev.into(), s.max_ev.into());
    let ev = match (mode, previous) {
        (Mode::Adapt { delta_seconds }, Some(p))
            if p[3] > 0. && p[0] >= s.min_ev as f64 && p[0] <= s.max_ev as f64 =>
        {
            let half = if target > p[0] {
                s.brighten_half_life_s
            } else {
                s.darken_half_life_s
            };
            target + (p[0] - target) * 2f64.powf(-f64::from(delta_seconds) / f64::from(half))
        }
        _ => target,
    };
    ([ev, target, mean, count as f64], bins)
}
pub fn pixel(p: [f32; 4], state: [f64; 4]) -> [u8; 4] {
    if state[3] == 0.
        || !p.iter().all(|v| v.is_finite())
        || p[..3].iter().any(|x| *x < 0.)
        || !(0.0..=1.0).contains(&p[3])
    {
        return [255, 0, 255, 255];
    }
    let gain = state[0].exp2();
    let rgb = [p[0] as f64 * gain, p[1] as f64 * gain, p[2] as f64 * gain];
    let peak = rgb.into_iter().fold(0., f64::max);
    let scale = if peak <= 0.25 {
        1.
    } else if peak >= 4. {
        1. / peak
    } else {
        (0.25 + 0.75 * (1. - (1. - (peak - 0.25) / 3.75).powi(5))) / peak
    };
    let code = |x: f64| {
        let v = x * scale;
        let y = if v <= 0.0031308 {
            12.92 * v
        } else {
            1.055 * v.powf(1. / 2.4) - 0.055
        };
        (y * 255.).round_ties_even() as u8
    };
    [
        code(rgb[0]),
        code(rgb[1]),
        code(rgb[2]),
        (p[3] * 255.).round_ties_even() as u8,
    ]
}
pub struct Receipt {
    pub state: ID3D11Texture2D,
    pub output: ID3D11Texture2D,
    pub input: Vec<[f32; 4]>,
    pub expected: [f64; 4],
}
impl Receipt {
    pub fn capture(
        g: &Gpu,
        auto: &Auto,
        o: &Output,
        input: Vec<[f32; 4]>,
        expected: [f64; 4],
    ) -> R<Self> {
        Ok(Self {
            state: snapshot(g, auto.state())?,
            output: snapshot(g, &o.texture)?,
            input,
            expected,
        })
    }
    pub fn check(&self, g: &Gpu) -> R<[f32; 4]> {
        let got = state_values(g, &self.state)?;
        for (i, (&v, &target)) in got.iter().zip(&self.expected).enumerate() {
            if !v.is_finite() || (f64::from(v) - target).abs() > if i == 3 { 0. } else { 0.0005 } {
                return Err(
                    format!("GPU state {got:?}, analytic state {:?}", self.expected).into(),
                );
            }
        }
        let out = g.read(&self.output)?;
        for (i, p) in out.as_chunks::<4>().0.iter().enumerate() {
            let want = pixel(self.input[i], self.expected);
            if p[..3]
                .iter()
                .zip(&want[..3])
                .any(|(a, b)| a.abs_diff(*b) > 1)
                || p[3] != want[3]
            {
                return Err(
                    format!("sample {i} output {p:?}, expected {want:?}; state {got:?}").into(),
                );
            }
        }
        Ok(got)
    }
}
