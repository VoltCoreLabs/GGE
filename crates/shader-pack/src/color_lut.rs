//! Strict bounded numeric 3D .cube subset for explicitly owned display-linear
//! Rec709. The file format itself establishes neither color space nor trust.
use crate::{
    color_grade::{self, Evidence, Stage},
    preview::{FrameKey, View, ViewFormat},
};
use std::io::Read;

pub const MIN_EDGE: u32 = 2;
pub const MAX_EDGE: u32 = 33;
pub const MAX_VALUES: usize = (MAX_EDGE * MAX_EDGE * MAX_EDGE) as usize;
pub const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_LINE_BYTES: usize = 256;
const MAX_LINES: usize = MAX_VALUES + 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ParseError {
    Io,
    Limit,
    Syntax,
    Directive,
    Domain,
    Value,
    Count,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ExactUnit {
    Zero,
    Interior,
    One,
}
/// Parse a bounded ordinary nonnegative decimal/scientific number. Validate
/// the exact lexical magnitude before binary32 rounding: e.g. 1.000...01
/// cannot round down into the unit domain, nor -1e-100 become permitted -0.
fn unit(token: &str) -> Option<(f32, ExactUnit)> {
    if token.is_empty() || token.len() > 32 {
        return None;
    }
    let (mantissa, exponent) = match token.split_once(['e', 'E']) {
        Some((m, e)) => {
            let exponent: i32 = e.parse().ok()?;
            if !(-128..=128).contains(&exponent) {
                return None;
            }
            (m, exponent)
        }
        None => (token, 0),
    };
    let negative = mantissa.starts_with('-');
    let mantissa = mantissa.strip_prefix(['-', '+']).unwrap_or(mantissa);
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = whole.bytes().chain(fraction.bytes());
    let count = whole.len() + fraction.len();
    if count == 0 || !digits.clone().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let first = digits.clone().position(|d| d != b'0');
    let Some(first) = first else {
        return Some((0., ExactUnit::Zero));
    };
    if negative {
        return None;
    }
    let decimal_position = (count - first) as i32 + exponent - fraction.len() as i32;
    let exact = match decimal_position {
        i if i <= 0 => ExactUnit::Interior,
        1 if digits.clone().nth(first) == Some(b'1')
            && digits.skip(first + 1).all(|d| d == b'0') =>
        {
            ExactUnit::One
        }
        _ => return None,
    };
    let value: f32 = token.parse().ok()?;
    // The parsed grid is canonical binary32 (only positive zero); raw
    // comparison is independent of CPU DAZ/FTZ and decoder conversion.
    if value.to_bits() > 1f32.to_bits() {
        return None;
    }
    Some((value, exact))
}

#[derive(Debug)]
pub struct Lut {
    edge: u32,
    atlas: Box<[[f32; 4]]>,
    identity: bool,
}
impl Lut {
    /// Caller supplies the already-authorized reader. No path, network,
    /// process or other resource is opened by this parser.
    pub fn read(reader: impl Read) -> Result<Self, ParseError> {
        let mut bytes = Vec::new();
        reader
            .take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| ParseError::Io)?;
        Self::parse(&bytes)
    }

    /// Canonical unit-domain grid order: R varies fastest, then G, then B.
    /// Optional unique TITLE and paired explicit exact DOMAIN_MIN/MAX precede
    /// data; the implicit domain is [0,1]^3. Comments are complete lines.
    pub fn parse(bytes: &[u8]) -> Result<Self, ParseError> {
        if bytes.len() > MAX_BYTES {
            return Err(ParseError::Limit);
        }
        let text = std::str::from_utf8(bytes).map_err(|_| ParseError::Syntax)?;
        let (mut edge, mut min, mut max, mut title) = (None, false, false, false);
        let mut atlas = Vec::new();
        for (i, line) in text.lines().enumerate() {
            if i >= MAX_LINES || line.len() > MAX_LINE_BYTES {
                return Err(ParseError::Limit);
            }
            if !line
                .bytes()
                .all(|b| b == b'\t' || (b' '..=b'~').contains(&b))
            {
                return Err(ParseError::Syntax);
            }
            let line = line.trim_ascii();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut fields = line.split_ascii_whitespace();
            let first = fields.next().expect("nonempty line");
            if atlas.is_empty() {
                match first {
                    "TITLE" if !title => {
                        let label = line[first.len()..].trim_ascii();
                        let label = label
                            .strip_prefix('"')
                            .and_then(|v| v.strip_suffix('"'))
                            .ok_or(ParseError::Directive)?;
                        if label.is_empty()
                            || label.len() > 96
                            || !label
                                .bytes()
                                .all(|b| (b' '..=b'~').contains(&b) && b != b'"' && b != b'\\')
                        {
                            return Err(ParseError::Directive);
                        }
                        title = true;
                        continue;
                    }
                    "LUT_3D_SIZE" if edge.is_none() => {
                        let token = fields.next().ok_or(ParseError::Directive)?;
                        let n: u32 = token.parse().map_err(|_| ParseError::Directive)?;
                        if !(MIN_EDGE..=MAX_EDGE).contains(&n)
                            || token != n.to_string()
                            || fields.next().is_some()
                        {
                            return Err(ParseError::Directive);
                        }
                        edge = Some(n);
                        atlas.reserve_exact((n * n * n) as usize);
                        continue;
                    }
                    "DOMAIN_MIN" | "DOMAIN_MAX" => {
                        let is_min = first == "DOMAIN_MIN";
                        let (seen, exact) = if is_min {
                            (&mut min, ExactUnit::Zero)
                        } else {
                            (&mut max, ExactUnit::One)
                        };
                        if *seen {
                            return Err(ParseError::Directive);
                        }
                        for _ in 0..3 {
                            if unit(fields.next().ok_or(ParseError::Domain)?).map(|p| p.1)
                                != Some(exact)
                            {
                                return Err(ParseError::Domain);
                            }
                        }
                        if fields.next().is_some() {
                            return Err(ParseError::Domain);
                        }
                        *seen = true;
                        continue;
                    }
                    _ => {}
                }
            }
            let n = edge.ok_or(ParseError::Directive)?;
            if min != max {
                return Err(ParseError::Domain);
            }
            if atlas.len() == (n * n * n) as usize {
                return Err(ParseError::Count);
            }
            let r = unit(first).ok_or(ParseError::Value)?.0;
            let g = unit(fields.next().ok_or(ParseError::Count)?)
                .ok_or(ParseError::Value)?
                .0;
            let b = unit(fields.next().ok_or(ParseError::Count)?)
                .ok_or(ParseError::Value)?
                .0;
            if fields.next().is_some() {
                return Err(ParseError::Count);
            }
            atlas.push([r, g, b, 0.]);
        }
        let edge = edge.ok_or(ParseError::Directive)?;
        if min != max {
            return Err(ParseError::Domain);
        }
        if atlas.len() != (edge * edge * edge) as usize {
            return Err(ParseError::Count);
        }
        let denom = (edge - 1) as f32;
        // Exact represented identity, not tolerance-based approximation.
        let identity = atlas.iter().enumerate().all(|(i, p)| {
            let i = i as u32;
            let [r, g, b] = [i % edge, (i / edge) % edge, i / (edge * edge)];
            p.map(f32::to_bits)
                == [
                    (r as f32 / denom).to_bits(),
                    (g as f32 / denom).to_bits(),
                    (b as f32 / denom).to_bits(),
                    0,
                ]
        });
        Ok(Self {
            edge,
            atlas: atlas.into_boxed_slice(),
            identity,
        })
    }
    pub fn edge(&self) -> u32 {
        self.edge
    }
    /// F4 atlas x=r+g*N, y=b. W is canonical reserved zero.
    pub fn atlas_extent(&self) -> [u32; 2] {
        [self.edge * self.edge, self.edge]
    }
    pub fn atlas_pixels(&self) -> &[[f32; 4]] {
        &self.atlas
    }
    pub fn is_identity(&self) -> bool {
        self.identity
    }
}

/// A .cube numeric file does not describe the transfer used to create it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LutSpace {
    OwnedDisplayLinearRec709,
    EncodedSceneLinearOrUnknown,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    MissingLut,
    UnknownLutSpace,
    MissingEvidence,
    StaleEvidence,
    WrongStage,
    Source,
    Extent,
}
#[derive(Clone, Copy, Debug)]
pub struct Work<'a> {
    frame: FrameKey,
    source: View,
    lut: &'a Lut,
}
impl<'a> Work<'a> {
    pub fn frame(self) -> FrameKey {
        self.frame
    }
    pub fn source(self) -> View {
        self.source
    }
    pub fn lut(self) -> &'a Lut {
        self.lut
    }
}
#[derive(Clone, Copy, Debug)]
pub enum Action<'a> {
    Original,
    Apply(Work<'a>),
}
/// OFF ignores optional data. An exact identity with an explicit known LUT
/// domain exports the original, no uploaded atlas, optional resource or draw.
/// An active LUT needs exact current owner source proof and its own explicit
/// display-linear space; the checked native graph then validates actual roles.
pub fn select<'a>(
    enabled: bool,
    lut: Option<(&'a Lut, LutSpace)>,
    frame: FrameKey,
    source: View,
    evidence: Option<Evidence>,
) -> Result<Action<'a>, Refusal> {
    if !enabled {
        return Ok(Action::Original);
    }
    let (lut, space) = lut.ok_or(Refusal::MissingLut)?;
    if space != LutSpace::OwnedDisplayLinearRec709 {
        return Err(Refusal::UnknownLutSpace);
    }
    if lut.is_identity() {
        return Ok(Action::Original);
    }
    let proof = evidence.ok_or(Refusal::MissingEvidence)?;
    if proof.frame != frame {
        return Err(Refusal::StaleEvidence);
    }
    if proof.stage != Stage::OwnedPostToneMapDisplayLinearRec709 {
        return Err(Refusal::WrongStage);
    }
    if proof.source != source
        || source.format != ViewFormat::Rgba32Float
        || source.samples != 1
        || source.mip_level != 0
        || source.array_slice != 0
    {
        return Err(Refusal::Source);
    }
    if !color_grade::extent_valid(source.extent) {
        return Err(Refusal::Extent);
    }
    Ok(Action::Apply(Work { frame, source, lut }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io, num::NonZeroU64};
    const IDENTITY: &str = "TITLE \"unit identity\"\r\n# R fastest\r\nDOMAIN_MIN -0e2 0 0\r\nLUT_3D_SIZE 2\r\nDOMAIN_MAX 1.0 10e-1 .1e1\r\n0 0 0\r\n1 0 0\r\n0 1 0\r\n1 1 0\r\n0 0 1\r\n1 0 1\r\n0 1 1\r\n1 1 1\r\n";
    #[test]
    fn bounded_cube_exact_domain_grid_order_and_owner_admission() {
        let identity = Lut::read(IDENTITY.as_bytes()).unwrap();
        assert!(identity.is_identity());
        assert_eq!(identity.atlas_extent(), [4, 2]);
        assert_eq!(identity.atlas_pixels()[1], [1., 0., 0., 0.]);
        assert_eq!(identity.atlas_pixels()[2], [0., 1., 0., 0.]);
        assert_eq!(identity.atlas_pixels()[4], [0., 0., 1., 0.]);
        // A nonidentity at one actual red-fastest grid node; no fuzzy identity.
        let changed = IDENTITY.replacen("\r\n1 0 0\r\n", "\r\n9.999e-1 0 0\r\n", 1);
        let lut = Lut::parse(changed.as_bytes()).unwrap();
        assert!(!lut.is_identity());
        assert_eq!(lut.atlas_pixels()[1][0], 0.9999f32);
        for bad in [
            IDENTITY.replacen("LUT_3D_SIZE 2", "LUT_3D_SIZE 1", 1),
            IDENTITY.replacen("LUT_3D_SIZE 2", "LUT_3D_SIZE 34", 1),
            IDENTITY.replacen("LUT_3D_SIZE 2", "LUT_3D_SIZE 2\nLUT_3D_SIZE 2", 1),
            IDENTITY.replacen("LUT_3D_SIZE 2", "LUT_1D_SIZE 2", 1),
            IDENTITY.replacen("LUT_3D_SIZE 2", "LUT_3D_SIZE 2\nLUT_3D_INPUT_RANGE 0 1", 1),
            IDENTITY.replacen("DOMAIN_MIN -0e2 0 0", "DOMAIN_MIN 1e-128 0 0", 1),
            IDENTITY.replacen(
                "DOMAIN_MAX 1.0 10e-1 .1e1",
                "DOMAIN_MAX 0.999999999999999999999999 1 1",
                1,
            ),
            IDENTITY.replacen("DOMAIN_MAX 1.0 10e-1 .1e1\r\n", "", 1),
            IDENTITY.replacen("TITLE \"unit identity\"", "TITLE \"a\"\nTITLE \"b\"", 1),
            IDENTITY.replacen("TITLE \"unit identity\"", "TITLE \"x\" injected", 1),
            IDENTITY.replacen("\r\n1 0 0\r\n", "\r\n1.00000000000000000001 0 0\r\n", 1),
            IDENTITY.replacen("\r\n1 0 0\r\n", "\r\n-1e-128 0 0\r\n", 1),
            IDENTITY.replacen("\r\n1 0 0\r\n", "\r\nNaN 0 0\r\n", 1),
            IDENTITY.replacen("\r\n1 0 0\r\n", "\r\nInf 0 0\r\n", 1),
            IDENTITY.replacen("\r\n1 0 0\r\n", "\r\n1 0 0 0\r\n", 1),
            IDENTITY.replacen("\r\n1 0 0\r\n", "\r\n", 1),
            format!("{IDENTITY}0 0 0\n"),
            format!("{IDENTITY}DOMAIN_MIN 0 0 0\n"),
        ] {
            assert!(
                Lut::parse(bad.as_bytes()).is_err(),
                "accepted malformed cube"
            );
        }
        assert!(Lut::parse(b"LUT_3D_SIZE 2\n\xff").is_err());
        assert_eq!(
            Lut::read(io::repeat(b' ').take(MAX_BYTES as u64 + 1)).unwrap_err(),
            ParseError::Limit
        );
        let max = format!("LUT_3D_SIZE 33\n{}", "0 0 0\n".repeat(MAX_VALUES));
        let max = Lut::parse(max.as_bytes()).unwrap();
        assert_eq!(
            (max.edge(), max.atlas_extent(), max.atlas_pixels().len()),
            (33, [1089, 33], MAX_VALUES)
        );
        // Explicit LUT and source spaces are independent of numeric data.
        let nz = |n| NonZeroU64::new(n).unwrap();
        let frame = FrameKey {
            device_generation: nz(1),
            frame_id: nz(2),
        };
        let source = View {
            resource: nz(7),
            format: ViewFormat::Rgba32Float,
            extent: [8, 3],
            samples: 1,
            mip_level: 0,
            array_slice: 0,
        };
        let evidence = Evidence {
            frame,
            source,
            stage: Stage::OwnedPostToneMapDisplayLinearRec709,
        };
        let selected = Some((&lut, LutSpace::OwnedDisplayLinearRec709));
        assert!(matches!(
            select(false, None, frame, source, None),
            Ok(Action::Original)
        ));
        assert!(matches!(
            select(
                true,
                Some((&identity, LutSpace::OwnedDisplayLinearRec709)),
                frame,
                source,
                None
            ),
            Ok(Action::Original)
        ));
        assert!(matches!(
            select(
                true,
                Some((&lut, LutSpace::EncodedSceneLinearOrUnknown)),
                frame,
                source,
                Some(evidence)
            ),
            Err(Refusal::UnknownLutSpace)
        ));
        assert!(matches!(
            select(true, selected, frame, source, None),
            Err(Refusal::MissingEvidence)
        ));
        assert!(matches!(
            select(
                true,
                selected,
                FrameKey {
                    frame_id: nz(3),
                    ..frame
                },
                source,
                Some(evidence)
            ),
            Err(Refusal::StaleEvidence)
        ));
        assert!(matches!(
            select(
                true,
                selected,
                frame,
                source,
                Some(Evidence {
                    stage: Stage::EncodedSceneLinearOrUnknown,
                    ..evidence
                })
            ),
            Err(Refusal::WrongStage)
        ));
        assert!(matches!(
            select(
                true,
                selected,
                frame,
                View {
                    resource: nz(8),
                    ..source
                },
                Some(evidence)
            ),
            Err(Refusal::Source)
        ));
        let Action::Apply(work) = select(true, selected, frame, source, Some(evidence)).unwrap()
        else {
            panic!()
        };
        assert_eq!((work.source(), work.frame()), (source, frame));
        assert!(std::ptr::eq(work.lut(), &lut));
    }
}
