//! Original small native overlay panel raster, no font service, borrowed images,
//! GPU metric fabrication or per-frame heap allocation. Pixels are display RGBA8.
use gge_core::overlay::{CpuTiming, Focus, Layout, OverlayControls, RenderPlan, RuntimeView};

pub(super) const BASE_WIDTH: u32 = 360;
pub(super) const BASE_HEIGHT: u32 = 228;
pub(super) const MAX_BYTES: u64 = (BASE_WIDTH as u64) * (BASE_HEIGHT as u64) * 9 * 4;
pub(super) const ACCENT: [u8; 4] = [60, 210, 255, 255];
const BG: [u8; 4] = [18, 25, 36, 232];
const FOCUS_BG: [u8; 4] = [38, 69, 90, 245];
const WHITE: [u8; 4] = [235, 242, 248, 255];
const MUTED: [u8; 4] = [163, 181, 198, 255];
const YELLOW: [u8; 4] = [255, 207, 110, 255];

const CONTROLS: [Focus; 5] = [
    Focus::Master,
    Focus::Preset,
    Focus::Effects,
    Focus::Comparison,
    Focus::Close,
];
// Exact half-open base-pixel row geometry shared by focus fill and hit test.
// The two-pixel vertical gaps and the transparent/outside margins are inert.
fn row_rect(row: usize) -> [u32; 4] {
    [12, 66 + 20 * row as u32, 336, 18]
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct PanelSpec {
    pub(super) width: u32,
    pub(super) height: u32,
    scale: u32,
}
impl PanelSpec {
    pub(super) fn for_layout(layout: Layout) -> Option<Self> {
        let dpi = u32::from(layout.dpi.get());
        // Bounded integer pixel scale; no invisible/truncated hit area on an undersized host.
        if !(72..=288).contains(&dpi) {
            return None;
        }
        let scale = ((dpi + 48) / 96).clamp(1, 3);
        let (width, height) = (BASE_WIDTH * scale, BASE_HEIGHT * scale);
        if width > layout.width.get() || height > layout.height.get() {
            return None;
        }
        Some(Self {
            width,
            height,
            scale,
        })
    }
    pub(super) fn bytes(self) -> usize {
        (self.width * self.height * 4) as usize
    }
    pub(super) fn hit(self, point: [i32; 2]) -> Option<Focus> {
        let x = u32::try_from(point[0]).ok()?;
        let y = u32::try_from(point[1]).ok()?;
        if x >= self.width || y >= self.height {
            return None;
        }
        let (x, y) = (x / self.scale, y / self.scale);
        CONTROLS.into_iter().enumerate().find_map(|(row, focus)| {
            let [left, top, width, height] = row_rect(row);
            ((left..left + width).contains(&x) && (top..top + height).contains(&y)).then_some(focus)
        })
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Visual {
    controls: OverlayControls,
    focus: Focus,
    runtime: RuntimeView,
    reading: bool,
    pending: bool,
    ack: bool,
    action_ready: bool,
    cpu: Option<CpuTiming>,
}
impl From<&RenderPlan> for Visual {
    fn from(p: &RenderPlan) -> Self {
        Self {
            controls: p.controls,
            focus: p.focus,
            runtime: p.runtime,
            reading: p.reading,
            pending: p.pending,
            ack: p.last_ack.is_some(),
            action_ready: p.action_binding.is_some(),
            cpu: p.owned_overlay_cpu,
        }
    }
}

// Original 5x7 pixel strokes, uppercase UI labels and exact decimal telemetry.
fn glyph(ch: u8) -> [u8; 7] {
    match ch {
        b'A' => [14, 17, 17, 31, 17, 17, 17],
        b'B' => [30, 17, 17, 30, 17, 17, 30],
        b'C' => [14, 17, 16, 16, 16, 17, 14],
        b'D' => [30, 17, 17, 17, 17, 17, 30],
        b'E' => [31, 16, 16, 30, 16, 16, 31],
        b'F' => [31, 16, 16, 30, 16, 16, 16],
        b'G' => [14, 17, 16, 23, 17, 17, 14],
        b'H' => [17, 17, 17, 31, 17, 17, 17],
        b'I' => [14, 4, 4, 4, 4, 4, 14],
        b'J' => [7, 2, 2, 2, 18, 18, 12],
        b'K' => [17, 18, 20, 24, 20, 18, 17],
        b'L' => [16, 16, 16, 16, 16, 16, 31],
        b'M' => [17, 27, 21, 21, 17, 17, 17],
        b'N' => [17, 25, 21, 19, 17, 17, 17],
        b'O' => [14, 17, 17, 17, 17, 17, 14],
        b'P' => [30, 17, 17, 30, 16, 16, 16],
        b'Q' => [14, 17, 17, 17, 21, 18, 13],
        b'R' => [30, 17, 17, 30, 20, 18, 17],
        b'S' => [15, 16, 16, 14, 1, 1, 30],
        b'T' => [31, 4, 4, 4, 4, 4, 4],
        b'U' => [17, 17, 17, 17, 17, 17, 14],
        b'V' => [17, 17, 17, 17, 17, 10, 4],
        b'W' => [17, 17, 17, 21, 21, 27, 17],
        b'X' => [17, 17, 10, 4, 10, 17, 17],
        b'Y' => [17, 17, 10, 4, 4, 4, 4],
        b'Z' => [31, 1, 2, 4, 8, 16, 31],
        b'0' => [14, 17, 19, 21, 25, 17, 14],
        b'1' => [4, 12, 4, 4, 4, 4, 14],
        b'2' => [14, 17, 1, 2, 4, 8, 31],
        b'3' => [30, 1, 1, 14, 1, 1, 30],
        b'4' => [2, 6, 10, 18, 31, 2, 2],
        b'5' => [31, 16, 16, 30, 1, 1, 30],
        b'6' => [14, 16, 16, 30, 17, 17, 14],
        b'7' => [31, 1, 2, 4, 8, 8, 8],
        b'8' => [14, 17, 17, 14, 17, 17, 14],
        b'9' => [14, 17, 17, 15, 1, 1, 14],
        b':' => [0, 4, 4, 0, 4, 4, 0],
        b'/' => [1, 2, 2, 4, 8, 8, 16],
        b'-' => [0, 0, 0, 31, 0, 0, 0],
        b'.' => [0, 0, 0, 0, 0, 4, 4],
        b' ' => [0; 7],
        _ => [14, 17, 1, 2, 4, 0, 4],
    }
}
struct Canvas<'a> {
    spec: PanelSpec,
    pixels: &'a mut [u8],
}
impl Canvas<'_> {
    fn rect(&mut self, x: u32, y: u32, w: u32, h: u32, color: [u8; 4]) {
        let s = self.spec.scale;
        let x0 = (x * s).min(self.spec.width);
        let x1 = ((x + w) * s).min(self.spec.width);
        let y0 = (y * s).min(self.spec.height);
        let y1 = ((y + h) * s).min(self.spec.height);
        for yy in y0..y1 {
            for xx in x0..x1 {
                let index = ((yy * self.spec.width + xx) * 4) as usize;
                self.pixels[index..index + 4].copy_from_slice(&color);
            }
        }
    }
    fn text(&mut self, mut x: u32, y: u32, text: &[u8], color: [u8; 4]) {
        // Base font cell 6x8, each glyph pixel is 2x2 at 96dpi, then DPI scale.
        for ch in text.iter().copied() {
            if x + 10 > BASE_WIDTH - 10 {
                break;
            }
            for (row, bits) in glyph(ch).into_iter().enumerate() {
                for col in 0..5 {
                    if bits & (1 << (4 - col)) != 0 {
                        self.rect(x + 2 * col, y + 2 * row as u32, 2, 2, color);
                    }
                }
            }
            x += 12;
        }
    }
    fn number(&mut self, x: u32, y: u32, mut value: u64, color: [u8; 4]) {
        let mut scratch = [0u8; 20];
        let mut start = scratch.len();
        loop {
            start -= 1;
            scratch[start] = b'0' + (value % 10) as u8;
            value /= 10;
            if value == 0 {
                break;
            }
        }
        self.text(x, y, &scratch[start..], color);
    }
}
pub(super) fn paint(spec: PanelSpec, visual: Visual, pixels: &mut [u8]) {
    debug_assert_eq!(pixels.len(), spec.bytes());
    pixels.fill(0);
    let mut c = Canvas { spec, pixels };
    c.rect(8, 8, 344, 212, BG);
    c.rect(8, 8, 344, 2, ACCENT);
    c.text(18, 16, b"GGE / OWNED HOST", ACCENT);
    let master = match visual.runtime {
        RuntimeView::Unavailable => {
            c.text(18, 34, b"RUNTIME UNAVAILABLE", MUTED);
            c.text(18, 50, b"REV N/A", MUTED);
            b"MASTER REQ: N/A".as_slice()
        }
        RuntimeView::Observed(obs) => {
            c.text(18, 34, b"RUNTIME OBSERVED", WHITE);
            c.text(18, 50, b"REV", MUTED);
            c.number(66, 50, obs.revision, WHITE);
            if obs.master_requested {
                b"MASTER REQ: ON".as_slice()
            } else {
                b"MASTER REQ: OFF".as_slice()
            }
        }
    };
    let (preset, effects) = if visual.controls == OverlayControls::MasterOnly {
        (b"PRESET: N/A".as_slice(), b"EFFECTS: N/A".as_slice())
    } else {
        (b"PRESET INTENT".as_slice(), b"EFFECTS INTENT".as_slice())
    };
    for (row, (focus, label)) in CONTROLS
        .into_iter()
        .zip([
            master,
            preset,
            effects,
            b"COMPARE: N/A".as_slice(),
            b"CLOSE".as_slice(),
        ])
        .enumerate()
    {
        let [left, top, width, height] = row_rect(row);
        let focused = focus == visual.focus && visual.controls.allows_focus(focus);
        if focused {
            c.rect(left, top, width, height, FOCUS_BG);
            c.rect(left, top, 3, height, ACCENT);
        }
        c.text(20, top + 2, label, if focused { WHITE } else { MUTED });
    }
    let status = if visual.reading {
        b"READING RUNTIME".as_slice()
    } else if visual.pending {
        b"PENDING ACK".as_slice()
    } else if visual.ack {
        b"ACK OBSERVED".as_slice()
    } else if visual.action_ready {
        b"INTENT READY".as_slice()
    } else {
        b"NO CURRENT INTENT".as_slice()
    };
    c.text(18, 172, status, if visual.pending { YELLOW } else { MUTED });
    c.text(18, 190, b"CPU NS", MUTED);
    if let Some(sample) = visual.cpu {
        c.number(102, 190, sample.duration_ns.get(), WHITE);
    } else {
        c.text(102, 190, b"N/A", MUTED);
    }
    c.text(18, 206, b"GPU N/A / NO FPS", MUTED);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_pixel_panel_uses_exact_telemetry_and_transparent_margin() {
        let spec = PanelSpec::for_layout(Layout::new(640, 480, 96).unwrap()).unwrap();
        let mut pixels = vec![0; spec.bytes()];
        let base = Visual {
            controls: OverlayControls::Prototype,
            focus: Focus::Master,
            runtime: RuntimeView::Unavailable,
            reading: false,
            pending: false,
            ack: false,
            action_ready: false,
            cpu: None,
        };
        paint(spec, base, &mut pixels);
        assert_eq!(&pixels[..4], &[0; 4]);
        let border = ((8 * spec.width + 10) * 4) as usize;
        assert_eq!(&pixels[border..border + 4], &ACCENT);
        let first = pixels.clone();
        let actual = Visual {
            focus: Focus::Close,
            runtime: RuntimeView::Observed(gge_core::overlay::RuntimeSnapshot {
                epoch: gge_core::overlay::RuntimeEpoch::new([1; 16]).unwrap(),
                revision: u64::MAX,
                frame: None,
                master_requested: true,
            }),
            ..base
        };
        paint(spec, actual, &mut pixels);
        assert_ne!(pixels, first);
        let master_only = Visual {
            controls: OverlayControls::MasterOnly,
            ..base
        };
        paint(spec, master_only, &mut pixels);
        assert_ne!(pixels, first);
        assert_eq!(&pixels[border..border + 4], &ACCENT);
        let master_pixels = pixels.clone();
        paint(
            spec,
            Visual {
                reading: true,
                ..master_only
            },
            &mut pixels,
        );
        assert_ne!(pixels, master_pixels);
        assert!(PanelSpec::for_layout(Layout::new(100, 100, 96).unwrap()).is_none());
        assert!(PanelSpec::for_layout(Layout::new(640, 480, 600).unwrap()).is_none());
        for (dpi, scale) in [(96, 1), (192, 2), (288, 3)] {
            let panel = PanelSpec::for_layout(Layout::new(1080, 684, dpi).unwrap()).unwrap();
            for (row, control) in CONTROLS.into_iter().enumerate() {
                let top = 66 + 20 * row as i32;
                assert_eq!(panel.hit([12 * scale, top * scale]), Some(control));
                assert_eq!(
                    panel.hit([348 * scale - 1, (top + 18) * scale - 1]),
                    Some(control)
                );
                assert_eq!(panel.hit([11 * scale, top * scale]), None);
                assert_eq!(panel.hit([348 * scale, top * scale]), None);
                assert_eq!(panel.hit([20 * scale, (top + 18) * scale]), None);
            }
            assert_eq!(panel.hit([-1, 68 * scale]), None);
            assert_eq!(panel.hit([20 * scale, -1]), None);
            assert_eq!(panel.hit([360 * scale, 68 * scale]), None);
        }
    }
}
