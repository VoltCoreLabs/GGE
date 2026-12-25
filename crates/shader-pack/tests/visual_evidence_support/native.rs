//! Actual Windows WARP readback capture. The owner explicitly opts in using an
//! existing private local parent. No replacement, deletion, guessed pixels,
//! game/screen acquisition, timestamps-as-FPS or production export path.
use super::codec::{self, Adapter, Case, Context, Pair, Wire};
use crate::gpu::{Gpu, R, Tex, id};
use gge_shader_pack::ao;
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use windows::{
    Win32::{
        Foundation::HANDLE,
        Graphics::{
            Direct3D11::*,
            Dxgi::{
                Common::DXGI_FORMAT_R32G32B32A32_FLOAT, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1,
                IDXGIDevice,
            },
        },
        Storage::FileSystem::{
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_NAME_NORMALIZED, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, GetDriveTypeW,
            GetFinalPathNameByHandleW,
        },
    },
    core::{Interface, PCWSTR},
};
pub(super) const ENV: &str = "GGE_VISUAL_CAPTURE_PARENT";
pub(crate) fn enabled() -> bool {
    env::var_os(ENV).is_some()
}
pub(crate) struct Capture<'a> {
    pub case: Case,
    pub geometry: ao::Frame,
    pub prior: Option<ao::Frame>,
    pub seed: Option<u32>,
    pub bundle_dir: &'a Path,
    pub manifest: &'a [u8],
    pub programs: &'a [&'a [u8]],
    pub wires: &'a [Wire<'a>],
    /// Exact actual same current frame source and receipt output native
    /// textures, while the verified readback/active receipt are still current.
    pub original: &'a ID3D11Texture2D,
    pub output: &'a ID3D11Texture2D,
    pub verified_before: &'a [[f32; 4]],
    pub verified_after: &'a [[f32; 4]],
}
fn valid_component(s: &str) -> bool {
    if s.is_empty()
        || matches!(s, "." | "..")
        || s.ends_with(['.', ' '])
        || s.chars().any(|c| c < ' ' || r#"<>:"/\|?*"#.contains(c))
    {
        return false;
    }
    let stem = s
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "NUL" | "AUX" | "CONIN$" | "CONOUT$"
    ) {
        return false;
    }
    !["COM", "LPT"].into_iter().any(|p| {
        stem.strip_prefix(p).is_some_and(|x| {
            matches!(
                x,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    })
}
fn components(path: &Path) -> R<(PathBuf, Vec<String>)> {
    let s = path
        .to_str()
        .ok_or("visual parent requires Unicode path")?
        .replace('/', "\\");
    let b = s.as_bytes();
    if b.len() < 4 || !b[0].is_ascii_alphabetic() || &b[1..3] != b":\\" {
        return Err("visual parent must be an existing absolute local drive directory; no UNC/device/relative paths".into());
    }
    let parts: Vec<String> = s[3..].split('\\').map(str::to_owned).collect();
    if parts.len() > 64 || parts.iter().any(|p| !valid_component(p)) {
        return Err("visual parent has unsafe/empty/aliased path components".into());
    }
    Ok((PathBuf::from(&s[..3]), parts))
}
fn exact_name(file: &File, path: &Path) -> R<()> {
    // Primary native normalized DOS name, not merely lexical path. This
    // refuses short-name/case/SUBST aliases and namespace substitutions.
    let mut buffer = [0u16; 32768];
    // SAFETY: the live file handle and writable array remain valid for the call.
    let n = unsafe {
        GetFinalPathNameByHandleW(
            HANDLE(file.as_raw_handle()),
            &mut buffer,
            FILE_NAME_NORMALIZED,
        )
    } as usize;
    if n == 0 || n >= buffer.len() {
        return Err("cannot verify exact normalized visual output path".into());
    }
    let actual = String::from_utf16(&buffer[..n])?;
    let expected = format!(
        r"\\?\{}",
        path.to_str().ok_or("visual path is not Unicode")?
    );
    if actual != expected {
        return Err("visual output path is an alias or changed native path".into());
    }
    Ok(())
}
fn pin(path: &Path) -> R<File> {
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    let m = file.metadata()?;
    if !m.is_dir() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err("visual evidence refuses non-directory/reparse ancestor".into());
    }
    exact_name(&file, path)?;
    Ok(file)
}
#[derive(Clone, Copy)]
enum Inventory {
    Pair,
    Profile,
}
pub(crate) struct NewFolder {
    inventory: Inventory,
    path: PathBuf,
    _guards: Vec<File>,
}
impl NewFolder {
    fn begin(parent: &Path, leaf: &str) -> R<Self> {
        Self::start(parent, leaf, Inventory::Pair)
    }
    pub(crate) fn begin_profile(parent: &Path, leaf: &str) -> R<Self> {
        if !matches!(
            leaf,
            "g02-ao-profile-matrix"
                | "g05-ssr-profile-matrix"
                | "g03-g04-diffuse-profile-matrix"
                | "g06-contact-profile-matrix"
                | "g07-fog-profile-matrix"
                | "g09-water-profile-matrix"
                | "g10-material-profile-matrix"
                | "g11-weather-profile-matrix"
                | "g08-cloud-shadow-profile-matrix"
        ) {
            return Err("invalid closed profile matrix case name".into());
        }
        Self::start(parent, leaf, Inventory::Profile)
    }
    fn start(parent: &Path, leaf: &str, inventory: Inventory) -> R<Self> {
        if !valid_component(leaf)
            || !leaf
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        {
            return Err("invalid closed visual evidence case name".into());
        }
        let (mut dir, parts) = components(parent)?;
        let wide: Vec<_> = dir
            .to_str()
            .ok_or("invalid local drive")?
            .encode_utf16()
            .chain([0])
            .collect();
        if !matches!(unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) }, 2 | 3 | 6) {
            return Err("visual evidence requires local fixed/removable/RAM disk".into());
        }
        let mut guards = vec![pin(&dir)?];
        for p in parts {
            dir.push(p);
            guards.push(pin(&dir)?);
        }
        dir.push(leaf);
        // Existing explicitly trusted/private parent only. Creation and opening
        // new child are separate; no claim against deliberate hostile concurrent
        // same-user mutation. Never opens/reuses an existing case child.
        fs::create_dir(&dir)?;
        guards.push(pin(&dir)?);
        Ok(Self {
            inventory,
            path: dir,
            _guards: guards,
        })
    }
    pub(crate) fn write_new(&self, name: &str, bytes: &[u8]) -> R<File> {
        let admitted = match self.inventory {
            Inventory::Pair => matches!(
                name,
                "original.rgba32f"
                    | "effect-on.rgba32f"
                    | "original.bmp"
                    | "effect-on.bmp"
                    | "shader-manifest.json"
                    | "complete.json"
            ),
            Inventory::Profile => matches!(
                name,
                "original.rgba32f"
                    | "original.bmp"
                    | "natural.rgba32f"
                    | "natural.bmp"
                    | "performance.rgba32f"
                    | "performance.bmp"
                    | "balanced.rgba32f"
                    | "balanced.bmp"
                    | "quality.rgba32f"
                    | "quality.bmp"
                    | "source-inputs.bin"
                    | "shader-manifest.json"
                    | "complete-profile.json"
            ),
        };
        if !admitted {
            return Err("invalid fixed visual filename".into());
        }
        let path = self.path.join(name);
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(&path)?;
        let m = file.metadata()?;
        if !m.is_file() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return Err("new visual file not ordinary".into());
        }
        exact_name(&file, &path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        file.seek(SeekFrom::Start(0))?;
        let mut exact = Vec::new();
        (&mut file)
            .take(bytes.len() as u64 + 1)
            .read_to_end(&mut exact)?;
        if exact != bytes {
            return Err("exact visual evidence file readback mismatch".into());
        }
        exact_name(&file, &path)?;
        Ok(file)
    }
}
pub(crate) fn executable_sha256() -> R<String> {
    const LIMIT: u64 = 512 * 1024 * 1024;
    let mut f = File::open(env::current_exe()?)?;
    let len = f.metadata()?.len();
    if len == 0 || len > LIMIT {
        return Err("native test executable exceeds bounded evidence hash size".into());
    }
    let mut hasher = Sha256::new();
    let mut total = 0u64;
    let mut buf = [0u8; 65536];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > len {
            return Err("native test executable changed during hash".into());
        }
        hasher.update(&buf[..n]);
    }
    if total != len || f.metadata()?.len() != len {
        return Err("native test executable size changed".into());
    }
    let mut hex = String::new();
    for b in hasher.finalize() {
        use std::fmt::Write;
        write!(&mut hex, "{b:02x}").expect("memory hex");
    }
    Ok(hex)
}
fn adapter(g: &Gpu) -> R<Adapter> {
    let dx: IDXGIDevice = g.device.cast()?;
    let a: IDXGIAdapter1 = unsafe { dx.GetAdapter()? }.cast()?;
    let info = unsafe { a.GetDesc1()? };
    if info.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0
        || id(&unsafe { g.ctx.GetDevice()? })? != id(&g.device)?
        || unsafe { g.ctx.GetType() } != D3D11_DEVICE_CONTEXT_IMMEDIATE
    {
        return Err("visual capture not actual owned WARP immediate context".into());
    }
    let name = String::from_utf16_lossy(info.Description.split(|&v| v == 0).next().unwrap_or(&[]));
    if name != g.adapter || unsafe { g.device.GetFeatureLevel() }.0 as u32 != g.level {
        return Err("visual actual adapter identity changed".into());
    }
    Ok(Adapter {
        name,
        vendor_id: info.VendorId,
        device_id: info.DeviceId,
        subsys_id: info.SubSysId,
        revision: info.Revision,
        flags: info.Flags,
        feature_level: g.level,
    })
}
fn read_texture(g: &Gpu, t: &ID3D11Texture2D, extent: [u32; 2], output: bool) -> R<Vec<[f32; 4]>> {
    if id(&unsafe { t.GetDevice()? })? != id(&g.device)? {
        return Err("foreign actual visual texture device".into());
    }
    let mut d = D3D11_TEXTURE2D_DESC::default();
    unsafe {
        t.GetDesc(&mut d);
    }
    let bind = if output {
        D3D11_BIND_UNORDERED_ACCESS.0
    } else {
        D3D11_BIND_SHADER_RESOURCE.0
    } as u32;
    if [d.Width, d.Height] != extent
        || d.Format != DXGI_FORMAT_R32G32B32A32_FLOAT
        || d.MipLevels != 1
        || d.ArraySize != 1
        || d.SampleDesc.Count != 1
        || d.SampleDesc.Quality != 0
        || d.Usage != D3D11_USAGE_DEFAULT
        || d.BindFlags & bind == 0
        || d.CPUAccessFlags != 0
        || d.MiscFlags != 0
    {
        return Err("visual texture not exact ordinary owned RGBA32F role".into());
    }
    // Actual fresh native staging readback. The wrapper has no fake/native
    // view handles and is used only for the existing verified Gpu read path.
    g.floats(&Tex {
        tex: t.clone(),
        srv: None,
        uav: None,
        rtv: None,
        dsv: None,
    })
}
fn raw_equal(a: &[[f32; 4]], b: &[[f32; 4]]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(a, b)| a.map(f32::to_bits) == b.map(f32::to_bits))
}
pub(crate) fn capture(g: &Gpu, r: Capture<'_>) -> R<()> {
    let Some(parent) = env::var_os(ENV) else {
        return Ok(());
    };
    capture_to(g, r, &PathBuf::from(parent))
}
fn capture_to(g: &Gpu, r: Capture<'_>, parent: &Path) -> R<()> {
    g.device_ok()?;
    if id(r.original)? == id(r.output)? {
        return Err("actual visual source aliases output".into());
    }
    let adapter = adapter(g)?;
    let layout = r.case.effect.layout();
    // Independently reverify actual private FXC output through the existing
    // strict bundle verifier and exact in-memory byte programs used by lab.
    let verified = gge_shader_pack::checked_programs(r.bundle_dir, layout)?;
    if verified.len() != r.programs.len()
        || verified
            .iter()
            .zip(r.programs)
            .any(|(a, b)| a.as_ref() != *b)
    {
        return Err("visual in-memory program bytes differ from verified bundle".into());
    }
    let file = File::open(r.bundle_dir.join("manifest.json"))?;
    let mut manifest = Vec::new();
    file.take(codec::MAX_MANIFEST as u64 + 1)
        .read_to_end(&mut manifest)?;
    if manifest != r.manifest {
        return Err("visual manifest differs from exact verified build".into());
    }
    let before = read_texture(g, r.original, r.geometry.extent, false)?;
    let after = read_texture(g, r.output, r.geometry.extent, true)?;
    if !raw_equal(&before, r.verified_before) || !raw_equal(&after, r.verified_after) {
        return Err("current native visual readback differs from previously verified current frame; stale capture refused".into());
    }
    g.device_ok()?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
    let ctx = Context {
        case: r.case,
        geometry: r.geometry,
        prior: r.prior,
        seed: r.seed,
        adapter,
        executable_sha256: executable_sha256()?,
        utc_unix_seconds: now.as_secs(),
        utc_subsec_nanos: now.subsec_nanos(),
    };
    let encoded = codec::encode(
        &ctx,
        Pair {
            manifest: r.manifest,
            programs: r.programs,
            wires: r.wires,
            before: &before,
            after: &after,
        },
    )?;
    // Pre-encode/validate all bytes before touching explicit owner output.
    let folder = NewFolder::begin(parent, r.case.name().as_str())?;
    let mut files = Vec::new();
    for (name, bytes) in &encoded.files {
        files.push(folder.write_new(name, bytes)?);
    }
    g.device_ok()?;
    files.push(folder.write_new("complete.json", &encoded.receipt)?); // successful pair only, not whole test/CI
    writeln!(
        std::io::stdout().lock(),
        "PASS actual native visual pair {} changed_rgb_pixels={} receipt_sha256={} WARP_only_timing_not_measured_game_unverified",
        r.case.name(),
        encoded.changed_pixels,
        gge_shader_pack::sha256_hex(&encoded.receipt)
    )?;
    std::io::stdout().lock().flush()?;
    Ok(())
}

// The native weather fixture exercises the complete real readback→file→receipt
// path in ordinary Windows CI inside a temporary private directory. Persistent
// owner output remains strictly opt-in for every case.
#[allow(
    dead_code,
    reason = "only the weather-light fixture executes the shared end-to-end writer self-test"
)]
pub(crate) fn capture_fixture(
    g: &Gpu,
    r: Capture<'_>,
    verify_fixture: impl FnOnce(&Path, &Path) -> R<()>,
) -> R<()> {
    if enabled() {
        return capture(g, r);
    }
    let owned = tempfile::tempdir()?;
    let canonical = owned.path().canonicalize()?;
    let parent = exact_fixture_path(&canonical)?;
    let name = r.case.name();
    let expected_before: Vec<_> = r
        .verified_before
        .iter()
        .flatten()
        .flat_map(|v| v.to_bits().to_le_bytes())
        .collect();
    let expected_after: Vec<_> = r
        .verified_after
        .iter()
        .flatten()
        .flat_map(|v| v.to_bits().to_le_bytes())
        .collect();
    let expected_manifest = r.manifest.to_vec();
    let bundle_canonical = r.bundle_dir.canonicalize()?;
    capture_to(g, r, parent)?;
    let case = parent.join(name);
    let receipt: serde_json::Value =
        serde_json::from_slice(&fs::read(case.join("complete.json"))?)?;
    assert_eq!(receipt["scope"], "owned_native_warp_matched_pair_only");
    assert_eq!(receipt["game"], false);
    assert_eq!(receipt["physical_gpu"], false);
    assert_eq!(receipt["timing"], "not_measured");
    assert!(receipt["changed_rgb_pixels"].as_u64().unwrap() > 0);
    assert_eq!(receipt["effect"], "g11-weather");
    assert_eq!(fs::read(case.join("original.rgba32f"))?, expected_before);
    assert_eq!(fs::read(case.join("effect-on.rgba32f"))?, expected_after);
    assert_eq!(
        fs::read(case.join("shader-manifest.json"))?,
        expected_manifest
    );
    let records = receipt["files"].as_array().unwrap();
    assert_eq!(records.len(), 5);
    for (record, name) in records.iter().zip([
        "original.rgba32f",
        "effect-on.rgba32f",
        "original.bmp",
        "effect-on.bmp",
        "shader-manifest.json",
    ]) {
        assert_eq!(record["file"], name);
        let bytes = fs::read(case.join(name))?;
        assert_eq!(record["bytes"], bytes.len());
        assert_eq!(record["sha256"], gge_shader_pack::sha256_hex(&bytes));
        if name.ends_with(".bmp") {
            assert_eq!(&bytes[..2], b"BM");
            assert_eq!(bytes.len(), 122 + expected_before.len() / 4);
        }
    }
    assert_eq!(fs::read_dir(&case)?.count(), 6);
    verify_fixture(&case, exact_fixture_path(&bundle_canonical)?)?;
    Ok(())
}
#[allow(dead_code, reason = "shared private native writer fixture path helper")]
fn exact_fixture_path(canonical: &Path) -> R<&Path> {
    let canonical = canonical.to_str().ok_or("test temp path is not Unicode")?;
    Ok(Path::new(
        canonical
            .strip_prefix(r"\\?\")
            .ok_or("test fixture must be local DOS path")?,
    ))
}

#[allow(
    dead_code,
    reason = "only the cloud-shadow native test executes the shared file writer adversarial fixture"
)]
pub(crate) fn verify_io_contract() -> R<()> {
    let owned = tempfile::tempdir()?;
    // Test only: canonicalize the fixture directory to its physical long name.
    // The production opt-in variable itself never accepts namespace paths.
    let canonical = owned.path().canonicalize()?;
    let parent = exact_fixture_path(&canonical)?;
    let name = "g08-cloud-shadow-test";
    let folder = NewFolder::begin(parent, name)?;
    let sentinel = b"private writer test only; not rendered pixels";
    let file = folder.write_new("original.rgba32f", sentinel)?;
    // Already held ordinary file and case directory must never be replaced.
    assert!(
        folder
            .write_new("original.rgba32f", b"would overwrite")
            .is_err()
    );
    assert!(folder.write_new("../outside", b"invalid").is_err());
    assert!(
        folder
            .write_new("natural.rgba32f", b"wrong inventory")
            .is_err()
    );
    assert!(NewFolder::begin(parent, name).is_err());
    drop(file);
    assert_eq!(
        fs::read(parent.join(name).join("original.rgba32f"))?,
        sentinel
    );
    assert!(!parent.join(name).join("complete.json").exists());
    for path in [
        r"relative",
        r"C:\x\..\y",
        r"C:\x:ads",
        r"C:\NUL",
        r"\\server\share",
        r"\\?\C:\x",
        r"C:\x\",
    ] {
        assert!(components(Path::new(path)).is_err(), "unsafe path {path}");
    }
    assert!(NewFolder::begin(&parent.join("absent"), "new").is_err());
    assert!(!parent.join("absent").exists());
    drop(folder);
    // Separate profile writer inventory must never be accepted by the pair
    // path, never clobber and never write a completed fake profile receipt.
    let matrix = NewFolder::begin_profile(parent, "g08-cloud-shadow-profile-matrix")?;
    let test = matrix.write_new("natural.rgba32f", sentinel)?;
    assert!(matrix.write_new("natural.rgba32f", b"overwrite").is_err());
    assert!(
        matrix
            .write_new("effect-on.rgba32f", b"wrong inventory")
            .is_err()
    );
    assert!(
        matrix
            .write_new("complete.json", b"wrong pair receipt")
            .is_err()
    );
    assert!(NewFolder::begin_profile(parent, "g08-cloud-shadow-profile-matrix").is_err());
    assert!(NewFolder::begin_profile(parent, "g08-invalid-profile-matrix").is_err());
    drop(test);
    assert_eq!(
        fs::read(
            parent
                .join("g08-cloud-shadow-profile-matrix")
                .join("natural.rgba32f")
        )?,
        sentinel
    );
    assert!(
        !parent
            .join("g08-cloud-shadow-profile-matrix")
            .join("complete-profile.json")
            .exists()
    );
    drop(matrix);
    Ok(())
}
