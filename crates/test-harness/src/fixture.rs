pub(crate) const WIDTH: u32 = 37;
pub(crate) const HEIGHT: u32 = 19;
pub(crate) const PATCH_W: u32 = 5;
pub(crate) const PATCH_H: u32 = 3;
pub(crate) const ROW_BYTES: usize = WIDTH as usize * 4;

#[derive(Clone, Copy)]
pub(crate) struct Frame {
    pub(crate) left: u32,
    pub(crate) top: u32,
    pub(crate) base: [u8; 4],
    pub(crate) ink: [u8; 4],
}

// Asymmetric channels include non-opaque alpha. The second marker touches the
// last row/column and changes palette, so a stale staging image cannot pass.
pub(crate) const FRAMES: [Frame; 2] = [
    Frame {
        left: 7,
        top: 4,
        base: [17, 103, 209, 255],
        ink: [233, 54, 149, 28],
    },
    Frame {
        left: WIDTH - PATCH_W,
        top: HEIGHT - PATCH_H,
        base: [92, 207, 11, 64],
        ink: [133, 31, 246, 254],
    },
];

/// The mapped allocation may have padding; only form a slice over initialized pixels.
pub(crate) fn row_offset(
    pitch: usize,
    y: u32,
    height: u32,
    bytes: usize,
) -> Result<usize, &'static str> {
    if y >= height || bytes == 0 || pitch < bytes {
        return Err("invalid mapped row layout");
    }
    pitch
        .checked_mul(y as usize)
        .filter(|&offset| {
            offset
                .checked_add(bytes)
                .is_some_and(|end| end <= isize::MAX as usize)
        })
        .ok_or("mapped row offset overflow")
}

impl Frame {
    pub(crate) fn validate_row(self, y: u32, row: &[u8]) -> Result<(), String> {
        if row.len() != ROW_BYTES || y >= HEIGHT {
            return Err(format!("invalid fixture row y={y}, bytes={}", row.len()));
        }
        for (x, pixel) in row.as_chunks::<4>().0.iter().enumerate() {
            let in_patch = (self.left..self.left + PATCH_W).contains(&(x as u32))
                && (self.top..self.top + PATCH_H).contains(&y);
            let expected = if in_patch { self.ink } else { self.base };
            if *pixel != expected {
                return Err(format!(
                    "pixel ({x},{y}) expected {expected:?}, read {pixel:?}"
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_stride_not_logical_width_controls_row_start() {
        assert_eq!(
            row_offset(256, HEIGHT - 1, HEIGHT, ROW_BYTES),
            Ok(256 * (HEIGHT as usize - 1))
        );
        assert!(row_offset(ROW_BYTES - 1, 0, HEIGHT, ROW_BYTES).is_err());
        assert!(row_offset(ROW_BYTES, HEIGHT, HEIGHT, ROW_BYTES).is_err());
        assert!(row_offset(usize::MAX, 1, HEIGHT, ROW_BYTES).is_err());
    }

    #[test]
    fn marker_at_last_texel_checks_alpha_and_extent() {
        let f = FRAMES[1];
        let mut row = f.base.repeat(WIDTH as usize - PATCH_W as usize);
        row.extend(f.ink.repeat(PATCH_W as usize));
        assert!(f.validate_row(HEIGHT - 1, &row).is_ok());
        *row.last_mut().unwrap() ^= 1;
        assert!(
            f.validate_row(HEIGHT - 1, &row)
                .unwrap_err()
                .contains("(36,18)")
        );
        assert!(f.validate_row(0, &row[..row.len() - 1]).is_err());
    }

    #[test]
    fn wrong_frame_and_shifted_marker_are_rejected() {
        let f = FRAMES[0];
        let mut row = f.base.repeat(WIDTH as usize);
        for x in f.left..f.left + PATCH_W {
            row[x as usize * 4..x as usize * 4 + 4].copy_from_slice(&f.ink);
        }
        assert!(f.validate_row(f.top, &row).is_ok());
        assert!(f.validate_row(f.top - 1, &row).is_err());
        assert!(FRAMES[1].validate_row(f.top, &row).is_err());
    }
}
