//! File output for the explicit owned-scene preview. The normal harness does no filesystem I/O here.
use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use windows::{
    Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_READ_ATTRIBUTES, FILE_SHARE_READ, GetDriveTypeW,
    },
    core::PCWSTR,
};

pub(crate) const NAMES: [&str; 3] = [
    "01-camera-a-key.png",
    "02-camera-b-key.png",
    "03-camera-b-raking.png",
];
pub(crate) struct Captured {
    pub(crate) generation: u64,
    pub(crate) frame: u64,
    pub(crate) submission: u64,
    pub(crate) tick: u64,
    pub(crate) camera: [f32; 3],
    pub(crate) lamp: &'static str,
    pub(crate) size: (u32, u32),
    /// Original packed GPU scanlines: top-left first, sRGB RGB and unmodified straight alpha.
    pub(crate) rgba: Vec<u8>,
}
impl Captured {
    fn encoded(&self) -> Result<Vec<u8>, String> {
        let pixels = (self.size.0 as usize)
            .checked_mul(self.size.1 as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or("invalid export extent")?;
        if self.size != crate::scene_model::SIZE || pixels != self.rgba.len() {
            return Err("export extent does not match packed RGBA8".into());
        }
        let mut bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut bytes, self.size.0, self.size.1);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            // The shader already performed the single transfer; this tag describes bytes, it does not transform them.
            enc.set_source_srgb(png::SrgbRenderingIntent::RelativeColorimetric);
            enc.add_text_chunk("Source".into(),format!("GGE synthetic-scene; generation={}; frame={}; submission={}; tick={}/60; camera={:.6},{:.6},{:.6}; lamp={}; top-left; straight-alpha",self.generation,self.frame,self.submission,self.tick,self.camera[0],self.camera[1],self.camera[2],self.lamp)).map_err(|e|format!("PNG provenance: {e}"))?;
            let mut writer = enc.write_header().map_err(|e| format!("PNG header: {e}"))?;
            writer
                .write_image_data(&self.rgba)
                .map_err(|e| format!("PNG image: {e}"))?;
            writer
                .finish()
                .map_err(|e| format!("PNG completion: {e}"))?;
        }
        Ok(bytes)
    }
}
fn encode_set(data: &[Captured]) -> Result<Vec<Vec<u8>>, String> {
    let [a, b, c] = data else {
        return Err("export needs three qualified native submissions".into());
    };
    if a.generation == 0
        || [b.generation, c.generation] != [a.generation; 2]
        || a.frame == 0
        || a.frame >= b.frame
        || b.frame != c.frame
        || a.submission == 0
        || !(a.submission < b.submission && b.submission < c.submission)
        || a.tick >= b.tick
        || b.tick != c.tick
        || a.camera == b.camera
        || b.camera != c.camera
        || [a.lamp, b.lamp, c.lamp] != ["key", "key", "raking"]
        || a.rgba == b.rgba
        || b.rgba == c.rgba
    {
        return Err("unmatched camera pair, replay, or unchanged display image".into());
    }
    data.iter().map(Captured::encoded).collect()
}

fn valid_name(s: &str) -> bool {
    if s.is_empty()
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
    for prefix in ["COM", "LPT"] {
        if let Some(n) = stem.strip_prefix(prefix)
            && matches!(
                n,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        {
            return false;
        }
    }
    true
}
/// Only a full drive-letter path on a fixed/removable/RAM disk is accepted. No UNC, device
/// namespace, relative components, alternate streams, or automatic creation of missing parents.
fn components(path: &Path) -> Result<(PathBuf, Vec<String>), String> {
    let s = path
        .to_str()
        .ok_or("export path must be Unicode")?
        .replace('/', "\\");
    let bytes = s.as_bytes();
    if bytes.len() < 4 || !bytes[0].is_ascii_alphabetic() || &bytes[1..3] != b":\\" {
        return Err(
            "export path must be an absolute local drive path with a new final folder".into(),
        );
    }
    let pieces: Vec<_> = s[3..].split('\\').map(str::to_owned).collect();
    if pieces.iter().any(|s| !valid_name(s)) {
        return Err("export path has an empty, unsafe or reserved component".into());
    }
    Ok((PathBuf::from(&s[..3]), pieces))
}
/// For an already-opened component, retain its handle without delete/write sharing until output completes.
/// OPEN_REPARSE_POINT lets us inspect each component itself rather than follow a junction.
fn pin(dir: &Path) -> Result<File, String> {
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(dir)
        .map_err(|e| format!("cannot pin export folder {}: {e}", dir.display()))?;
    let m = file
        .metadata()
        .map_err(|e| format!("export folder metadata: {e}"))?;
    if !m.is_dir() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err("export refuses a non-directory or reparse point".into());
    }
    Ok(file)
}
pub(crate) struct Destination {
    root: PathBuf,
    parts: Vec<String>,
}
impl Destination {
    pub(crate) fn new(path: &Path) -> Result<Self, String> {
        let (root, parts) = components(path)?;
        let wide: Vec<_> = root
            .to_str()
            .ok_or("invalid root")?
            .encode_utf16()
            .chain([0])
            .collect();
        // SAFETY: NUL-terminated drive root, no input selection or probing outside the requested path.
        // Documented Win32 drive kinds: 2 removable, 3 fixed, 6 RAM disk. Network/unknown refused.
        if !matches!(unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) }, 2 | 3 | 6) {
            return Err("export requires a local disk, not a network/unknown drive".into());
        }
        Ok(Self { root, parts })
    }
    pub(crate) fn begin(self) -> Result<NewDirectory, String> {
        let (leaf, parents) = self.parts.split_last().ok_or("missing output folder")?;
        let mut dir = self.root;
        let mut guards = vec![pin(&dir)?];
        for p in parents {
            dir.push(p);
            guards.push(pin(&dir)?);
        }
        dir.push(leaf);
        // Owner-controlled non-shared parent only. Creation and opening the new directory
        // are separate operations: no claim of identity continuity against a concurrent rename.
        // If a file or directory already exists at creation time, bail without opening it.
        fs::create_dir(&dir).map_err(|e| {
            if e.kind() == ErrorKind::AlreadyExists {
                format!(
                    "output already exists, nothing overwritten: {}",
                    dir.display()
                )
            } else {
                format!("cannot create new output {}: {e}", dir.display())
            }
        })?;
        guards.push(pin(&dir)?);
        Ok(NewDirectory {
            dir,
            _guards: guards,
        })
    }
    pub(crate) fn write(self, data: &[Captured]) -> Result<(), String> {
        let encoded = encode_set(data)?;
        let target = self.begin()?;
        for (name, bytes) in NAMES.into_iter().zip(encoded) {
            target.write_new(name, &bytes)?;
        }
        Ok(())
    }
}
/// Pinned new, owner-controlled directory. Never replace an existing file or remove by path.
/// The trusted/private parent restriction from Destination still applies.
pub(crate) struct NewDirectory {
    dir: PathBuf,
    _guards: Vec<File>,
}
impl NewDirectory {
    pub(crate) fn write_new(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        if !valid_name(name) {
            return Err("invalid fixed export filename".into());
        }
        let path = self.dir.join(name);
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(&path)
            .map_err(|e| format!("cannot create {name} in new output folder: {e}"))?;
        f.write_all(bytes)
            .and_then(|_| f.sync_all())
            .map_err(|e| format!("writing {name}; new output directory may be incomplete: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_traversal_unc_device_streams_and_reserved_components() {
        for p in [
            r"..\out",
            r"C:\a\..\out",
            r"C:\a\.\out",
            r"\\host\share\out",
            r"\\?\C:\a\out",
            r"C:\a\name:stream",
            r"C:\a\NUL.xxx",
            r"C:\a\LPT¹",
            r"C:\a\dir. ",
            r"C:\a\\dir",
            r"C:\a\",
        ] {
            assert!(components(Path::new(p)).is_err(), "{p}")
        }
        assert!(components(Path::new(r"D:\проверки\новый-кадр")).is_ok());
    }
    #[test]
    fn independent_png_decode_preserves_asymmetric_rows_alpha_and_tag() {
        use std::io::Cursor;
        let size = crate::scene_model::SIZE;
        let rgba: Vec<u8> = (0..size.1)
            .flat_map(|y| (0..size.0).flat_map(move |x| [x as u8, y as u8, 17, (x ^ y) as u8]))
            .collect();
        let data = Captured {
            generation: 2,
            frame: 1,
            submission: 5,
            tick: 0,
            camera: [0.; 3],
            lamp: "key",
            size,
            rgba,
        };
        let bytes = data.encoded().unwrap();
        let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
        assert_eq!(
            reader.info().srgb,
            Some(png::SrgbRenderingIntent::RelativeColorimetric)
        );
        assert!(
            reader
                .info()
                .uncompressed_latin1_text
                .iter()
                .any(|c| c.keyword == "Source" && c.text.contains("submission=5"))
        );
        let mut decoded = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut decoded).unwrap();
        assert_eq!(
            (info.width, info.height, info.color_type, info.bit_depth),
            (size.0, size.1, png::ColorType::Rgba, png::BitDepth::Eight)
        );
        assert_eq!(decoded, data.rgba);
    }
}
