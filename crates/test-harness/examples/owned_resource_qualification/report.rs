//! Finite native-resource qualification receipt. No arbitrary descriptor input,
//! GPU execution, effect availability, or physical memory claim.
use std::{
    ffi::OsString,
    io::{self, Write},
};
pub(super) const EXTENT: [u32; 2] = [8, 4];
pub(super) const CONSTANT_BYTES: u32 = 64;
pub(super) const ELEMENTS: u32 = 16;
pub(super) const STRIDE: u32 = 16;
pub(super) const CASE_COUNT: usize = 28;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Driver {
    Warp,
    Hardware,
}
impl Driver {
    pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Self, &'static str> {
        let mut a = args.into_iter();
        let d = match a.next().as_deref().and_then(|v| v.to_str()) {
            Some("--warp") => Self::Warp,
            Some("--hardware") => Self::Hardware,
            _ => return Err("exactly one --warp or --hardware required"),
        };
        if a.next().is_some() {
            return Err("no other arguments");
        }
        Ok(d)
    }
    fn token(self) -> &'static str {
        match self {
            Self::Warp => "warp",
            Self::Hardware => "hardware",
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Format {
    Rgba8,
    Rgba16,
    Rgba32,
    R32Float,
    R32Uint,
    R16,
    Rg16,
}
impl Format {
    pub fn token(self) -> &'static str {
        match self {
            Self::Rgba8 => "rgba8_unorm",
            Self::Rgba16 => "rgba16_float",
            Self::Rgba32 => "rgba32_float",
            Self::R32Float => "r32_float",
            Self::R32Uint => "r32_uint",
            Self::R16 => "r16_float",
            Self::Rg16 => "rg16_float",
        }
    }
    fn bytes(self) -> u64 {
        match self {
            Self::Rgba8 | Self::R32Float | Self::R32Uint | Self::Rg16 => 4,
            Self::Rgba16 => 8,
            Self::Rgba32 => 16,
            Self::R16 => 2,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Role {
    Color,
    Storage,
    ColorStorage,
}
impl Role {
    fn token(self) -> &'static str {
        match self {
            Self::Color => "color",
            Self::Storage => "storage",
            Self::ColorStorage => "color_storage",
        }
    }
    pub fn rtv(self) -> bool {
        self != Self::Storage
    }
    pub fn uav(self) -> bool {
        self != Self::Color
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Depth {
    D32,
    D24S8,
}
impl Depth {
    pub fn names(self) -> [&'static str; 3] {
        match self {
            Self::D32 => ["r32_typeless", "d32_float", "r32_float"],
            Self::D24S8 => [
                "r24g8_typeless",
                "d24_unorm_s8_uint",
                "r24_unorm_x8_typeless",
            ],
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Structured {
    ReadOnly,
    ReadWrite,
    Append,
    Counter,
}
impl Structured {
    fn token(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::ReadWrite => "read_write",
            Self::Append => "append",
            Self::Counter => "counter",
        }
    }
    pub fn uav(self) -> bool {
        self != Self::ReadOnly
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Case {
    Texture(Format, Role),
    Depth(Depth),
    Constants,
    Structured(Structured),
}
impl Case {
    pub fn matrix() -> Vec<Self> {
        let mut cases = Vec::with_capacity(CASE_COUNT);
        for f in [
            Format::Rgba8,
            Format::Rgba16,
            Format::Rgba32,
            Format::R32Float,
            Format::R32Uint,
            Format::R16,
            Format::Rg16,
        ] {
            for role in [Role::Color, Role::Storage, Role::ColorStorage] {
                cases.push(Self::Texture(f, role));
            }
        }
        cases.extend([
            Self::Depth(Depth::D32),
            Self::Depth(Depth::D24S8),
            Self::Constants,
            Self::Structured(Structured::ReadOnly),
            Self::Structured(Structured::ReadWrite),
            Self::Structured(Structured::Append),
            Self::Structured(Structured::Counter),
        ]);
        cases
    }
    pub fn probes(self) -> [Option<&'static str>; 3] {
        match self {
            Self::Texture(f, _) => [Some(f.token()), None, None],
            Self::Depth(d) => d.names().map(Some),
            Self::Constants | Self::Structured(_) => [None; 3],
        }
    }
    pub fn logical_bytes(self) -> u64 {
        match self {
            Self::Texture(f, _) => u64::from(EXTENT[0]) * u64::from(EXTENT[1]) * f.bytes(),
            Self::Depth(_) => u64::from(EXTENT[0]) * u64::from(EXTENT[1]) * 4,
            Self::Constants => u64::from(CONSTANT_BYTES),
            Self::Structured(_) => u64::from(ELEMENTS) * u64::from(STRIDE),
        }
    }
    pub fn native_refs(self) -> usize {
        match self {
            Self::Texture(_, role) => 2 + usize::from(role.rtv()) + usize::from(role.uav()),
            Self::Depth(_) => 3,
            Self::Constants => 1,
            Self::Structured(role) => 2 + usize::from(role.uav()),
        }
    }
    pub fn required_baseline(self) -> bool {
        matches!(
            self,
            Self::Texture(Format::Rgba8, Role::Color)
                | Self::Depth(Depth::D32)
                | Self::Constants
                | Self::Structured(Structured::ReadWrite)
        )
    }
    fn tokens(self) -> [&'static str; 3] {
        match self {
            Self::Texture(f, r) => ["texture2d", f.token(), r.token()],
            Self::Depth(d) => ["depth2d", d.names()[1], "depth_srv"],
            Self::Constants => ["buffer", "not_applicable", "constants"],
            Self::Structured(s) => ["structured_buffer", "not_applicable", s.token()],
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Probe {
    pub format: &'static str,
    pub required: u32,
    pub hr: i32,
    pub flags: Option<u32>,
}
impl Probe {
    pub fn from_raw(format: &'static str, required: u32, hr: i32, output: u32) -> Self {
        Self {
            format,
            required,
            hr,
            flags: (hr == 0).then_some(output),
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Options {
    pub hr: i32,
    pub constant_offsetting: Option<bool>,
    pub partial_update: Option<bool>,
    pub clear_view: Option<bool>,
}
impl Options {
    pub fn from_raw(hr: i32, offsetting: bool, partial: bool, clear: bool) -> Self {
        Self {
            hr,
            constant_offsetting: (hr == 0).then_some(offsetting),
            partial_update: (hr == 0).then_some(partial),
            clear_view: (hr == 0).then_some(clear),
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Metadata {
    pub driver: Driver,
    pub adapter_flags: u32,
    pub software: bool,
    pub feature_level: &'static str,
    pub vendor: u32,
    pub device: u32,
    pub options: Options,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Admission {
    Created {
        logical_bytes: u64,
        native_refs: usize,
    },
    UnsupportedFormat,
    NativeFailure(i32),
    DeviceRemoved(i32),
    ProbeUnreported,
    InvariantFailure,
    NotAttemptedStopped,
}
impl Admission {
    fn token(self) -> &'static str {
        match self {
            Self::Created { .. } => "created_verified",
            Self::UnsupportedFormat => "arena_unsupported_format",
            Self::NativeFailure(_) => "arena_native_failure",
            Self::DeviceRemoved(_) => "device_removed",
            Self::ProbeUnreported => "not_attempted_unreported_probe",
            Self::InvariantFailure => "arena_or_view_invariant_failure",
            Self::NotAttemptedStopped => "not_attempted_stopped",
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct CaseRow {
    pub case: Case,
    pub probes: [Option<Probe>; 3],
    pub admission: Admission,
    pub retired: Option<bool>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Advertised {
    Yes,
    Missing,
    Unreported,
    NotApplicable,
    NotAttempted,
}
impl Advertised {
    fn token(self) -> &'static str {
        match self {
            Self::Yes => "all_required_bits",
            Self::Missing => "missing_required_bits",
            Self::Unreported => "unreported",
            Self::NotApplicable => "not_applicable",
            Self::NotAttempted => "not_attempted",
        }
    }
}
impl CaseRow {
    pub fn advertised(self) -> Advertised {
        if self.admission == Admission::NotAttemptedStopped {
            return Advertised::NotAttempted;
        }
        let probes = self.probes.into_iter().flatten().collect::<Vec<_>>();
        if probes.is_empty() {
            Advertised::NotApplicable
        } else if probes.iter().any(|p| p.flags.is_none()) {
            Advertised::Unreported
        } else if probes
            .iter()
            .all(|p| p.flags.is_some_and(|f| f & p.required == p.required))
        {
            Advertised::Yes
        } else {
            Advertised::Missing
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Stop {
    Complete,
    Deadline,
    DeviceRemoved,
    InvariantFailure,
}
impl Stop {
    fn token(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Deadline => "deadline",
            Self::DeviceRemoved => "device_removed",
            Self::InvariantFailure => "invariant_failure",
        }
    }
}
pub(super) struct Report {
    meta: Metadata,
    rows: Vec<CaseRow>,
    matrix: Vec<Case>,
    stopped: Option<Stop>,
}
impl Report {
    pub fn new(meta: Metadata) -> Result<Self, &'static str> {
        // DXGI_ADAPTER_FLAG_SOFTWARE = 2, compared to the actual adapter bits.
        if meta.software != (meta.adapter_flags & 2 != 0)
            || meta.software != (meta.driver == Driver::Warp)
            || !matches!(meta.feature_level, "11_0" | "11_1")
            || [
                meta.options.constant_offsetting,
                meta.options.partial_update,
                meta.options.clear_view,
            ]
            .iter()
            .any(|value| value.is_some() != (meta.options.hr == 0))
        {
            return Err("inconsistent native adapter/options observation");
        }
        Ok(Self {
            meta,
            rows: Vec::with_capacity(CASE_COUNT),
            matrix: Case::matrix(),
            stopped: None,
        })
    }
    pub fn next_case(&self) -> Option<Case> {
        if self.stopped.is_some() {
            None
        } else {
            self.matrix.get(self.rows.len()).copied()
        }
    }
    pub fn append(&mut self, row: CaseRow) -> Result<(), &'static str> {
        if self.next_case() != Some(row.case)
            || row.admission == Admission::NotAttemptedStopped
            || row.retired.is_none()
        {
            return Err("invalid case order or missing retirement observation");
        }
        if row
            .probes
            .iter()
            .zip(row.case.probes())
            .any(|(actual, expected)| match (actual, expected) {
                (Some(p), Some(name)) => {
                    p.format != name || p.required == 0 || p.flags.is_some() != (p.hr == 0)
                }
                (None, None) => false,
                _ => true,
            })
        {
            return Err("invalid exact format probe receipt");
        }
        if let Admission::Created {
            logical_bytes,
            native_refs,
        } = row.admission
            && (logical_bytes != row.case.logical_bytes()
                || native_refs != row.case.native_refs()
                || row.retired != Some(true)
                || row.advertised() == Advertised::Unreported)
        {
            return Err("invalid actual native creation witness");
        }
        if row.admission == Admission::ProbeUnreported && row.advertised() != Advertised::Unreported
        {
            return Err("unknown probe refusal without unreported probe");
        }
        if matches!(
            row.admission,
            Admission::Created { .. } | Admission::UnsupportedFormat | Admission::NativeFailure(_)
        ) && row.advertised() == Advertised::Unreported
        {
            return Err("attempted allocation after unreported required probe");
        }
        if matches!(row.admission,Admission::NativeFailure(hr)|Admission::DeviceRemoved(hr) if hr>=0)
        {
            return Err("nonnegative HRESULT cannot be native failure");
        }
        if matches!(row.admission, Admission::DeviceRemoved(_)) {
            self.stopped = Some(Stop::DeviceRemoved);
        } else if row.admission == Admission::InvariantFailure || row.retired != Some(true) {
            self.stopped = Some(Stop::InvariantFailure);
        }
        self.rows.push(row);
        Ok(())
    }
    pub fn stop(&mut self, reason: Stop) {
        if self.stopped.is_none() {
            self.stopped = Some(reason);
        }
    }
    pub fn finish(&mut self) -> Result<(), &'static str> {
        if self.rows.len() != CASE_COUNT && self.stopped.is_none() {
            return Err("unfinished qualification without stop");
        }
        if self.stopped.is_none() {
            self.stopped = Some(Stop::Complete);
        }
        while let Some(&case) = self.matrix.get(self.rows.len()) {
            self.rows.push(CaseRow {
                case,
                probes: [None; 3],
                admission: Admission::NotAttemptedStopped,
                retired: None,
            });
        }
        Ok(())
    }
    pub fn baseline_verified(&self) -> bool {
        self.matrix
            .iter()
            .filter(|case| case.required_baseline())
            .all(|case| {
                self.rows.iter().any(|r| {
                    r.case == *case
                        && matches!(r.admission, Admission::Created { .. })
                        && r.retired == Some(true)
                        && matches!(r.advertised(), Advertised::Yes | Advertised::NotApplicable)
                })
            })
    }
    pub fn created_count(&self) -> usize {
        self.rows
            .iter()
            .filter(|r| matches!(r.admission, Admission::Created { .. }))
            .count()
    }
    pub fn successful(&self) -> bool {
        self.rows.len() == CASE_COUNT
            && self.stopped == Some(Stop::Complete)
            && self.meta.options.hr == 0
            && self.baseline_verified()
            && self.rows.iter().all(|r| {
                r.retired == Some(true)
                    && match r.admission {
                        Admission::Created { .. } => {
                            matches!(r.advertised(), Advertised::Yes | Advertised::NotApplicable)
                        }
                        Admission::UnsupportedFormat => r.advertised() == Advertised::Missing,
                        _ => false,
                    }
            })
    }
    pub fn write_csv(&self, out: &mut impl Write) -> io::Result<()> {
        if self.rows.len() != CASE_COUNT {
            return Err(io::Error::other("unfinished qualification receipt"));
        }
        let stop = self
            .stopped
            .ok_or_else(|| io::Error::other("unterminated qualification"))?;
        writeln!(
            out,
            "schema,scope,requested_driver,observed_software,adapter_flags,feature_level,vendor_id,device_id,options_hresult,constant_buffer_offsetting,constant_buffer_partial_update,clear_view,planned_cases,created_cases,required_baseline_verified,qualification_complete,run_stop,case,kind,format,role,required_baseline,expected_logical_bytes,probe0_format,probe0_required_bits,probe0_hresult,probe0_flags,probe1_format,probe1_required_bits,probe1_hresult,probe1_flags,probe2_format,probe2_required_bits,probe2_hresult,probe2_flags,advertised,arena_result,arena_hresult,actual_logical_bytes,actual_owned_native_refs,retired_owner_zero_refs"
        )?;
        let n = |v: Option<u32>| v.map(|n| n.to_string()).unwrap_or_default();
        let bool_field = |v: Option<bool>| v.map(|n| n.to_string()).unwrap_or_default();
        for (i, row) in self.rows.iter().enumerate() {
            let mut f = vec![
                "1".to_owned(),
                "owned_native_resource_creation_only".to_owned(),
                self.meta.driver.token().to_owned(),
                self.meta.software.to_string(),
                self.meta.adapter_flags.to_string(),
                self.meta.feature_level.to_owned(),
                self.meta.vendor.to_string(),
                self.meta.device.to_string(),
                self.meta.options.hr.to_string(),
                bool_field(self.meta.options.constant_offsetting),
                bool_field(self.meta.options.partial_update),
                bool_field(self.meta.options.clear_view),
                CASE_COUNT.to_string(),
                self.created_count().to_string(),
                self.baseline_verified().to_string(),
                self.successful().to_string(),
                stop.token().to_owned(),
                i.to_string(),
            ];
            f.extend(row.case.tokens().map(str::to_owned));
            f.extend([
                row.case.required_baseline().to_string(),
                row.case.logical_bytes().to_string(),
            ]);
            for probe in row.probes {
                if let Some(p) = probe {
                    f.extend([
                        p.format.to_owned(),
                        p.required.to_string(),
                        p.hr.to_string(),
                        n(p.flags),
                    ]);
                } else {
                    f.extend([String::new(), String::new(), String::new(), String::new()]);
                }
            }
            let (hr, bytes, refs) = match row.admission {
                Admission::Created {
                    logical_bytes,
                    native_refs,
                } => (
                    String::new(),
                    logical_bytes.to_string(),
                    native_refs.to_string(),
                ),
                Admission::NativeFailure(hr) | Admission::DeviceRemoved(hr) => {
                    (hr.to_string(), String::new(), String::new())
                }
                _ => (String::new(), String::new(), String::new()),
            };
            f.extend([
                row.advertised().token().to_owned(),
                row.admission.token().to_owned(),
                hr,
                bytes,
                refs,
                bool_field(row.retired),
            ]);
            writeln!(out, "{}", f.join(","))?;
        }
        Ok(())
    }
}
#[cfg(test)]
#[path = "report_tests.rs"]
mod tests;
