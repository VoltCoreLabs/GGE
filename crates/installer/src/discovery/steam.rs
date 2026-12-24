//! A conservative, read-only subset of Steam's text appmanifest format.
//! Manifest bookkeeping is not independent evidence of edition, executable build,
//! entitlement, completeness of the files, or permission to modify an installation.
use super::{Discovery, MAX_MANIFEST_BYTES, SelectedFolder, UnknownReason, classify, location_key};
use gge_core::compatibility::Storefront;

const MAX_TOKEN_BYTES: usize = 4096;
const MAX_TOKENS: usize = 4096;
const MAX_DEPTH: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SteamMatch {
    /// A well-formed manifest for another AppID does not reject the selected game.
    OtherProduct,
    Assessment(Discovery),
}

type Parsed<T> = Result<T, UnknownReason>;

enum Token {
    Text(String),
    Open,
    Close,
}

struct Parser<'a> {
    rest: &'a str,
    tokens: usize,
}

impl Parser<'_> {
    fn next(&mut self) -> Parsed<Option<Token>> {
        // Only comments between tokens: comment-like text within quotes is data.
        loop {
            self.rest = self.rest.trim_ascii_start();
            if let Some(comment) = self.rest.strip_prefix("//") {
                self.rest = comment.find(['\r', '\n']).map_or("", |i| &comment[i..]);
            } else {
                break;
            }
        }
        let Some(first) = self.rest.as_bytes().first() else {
            return Ok(None);
        };
        if self.tokens == MAX_TOKENS {
            return Err(UnknownReason::SizeLimit);
        }
        self.tokens += 1;
        let token = match first {
            b'{' => Token::Open,
            b'}' => Token::Close,
            b'"' => return self.quoted().map(|s| Some(Token::Text(s))),
            // Unquoted tokens, #include/#base and platform conditionals are outside
            // this subset. Never evaluate a directive or read a referenced file.
            _ => return Err(UnknownReason::InvalidManifest),
        };
        self.rest = &self.rest[1..];
        Ok(Some(token))
    }

    fn quoted(&mut self) -> Parsed<String> {
        let mut value = String::new();
        let mut chars = self.rest[1..].char_indices();
        while let Some((i, c)) = chars.next() {
            if i > MAX_TOKEN_BYTES {
                return Err(UnknownReason::SizeLimit);
            }
            match c {
                '"' => {
                    self.rest = &self.rest[i + 2..];
                    return Ok(value);
                }
                '\\' => match chars.next().map(|(_, c)| c) {
                    Some('"') => value.push('"'),
                    Some('\\') => value.push('\\'),
                    Some('n') => value.push('\n'),
                    Some('r') => value.push('\r'),
                    Some('t') => value.push('\t'),
                    _ => return Err(UnknownReason::InvalidManifest),
                },
                c if c.is_control() => return Err(UnknownReason::InvalidManifest),
                c => value.push(c),
            }
        }
        Err(UnknownReason::InvalidManifest)
    }

    fn block(&mut self, depth: usize, fields: &mut Fields) -> Parsed<()> {
        if depth > MAX_DEPTH {
            return Err(UnknownReason::SizeLimit);
        }
        loop {
            let key = match self.next()? {
                Some(Token::Close) => return Ok(()),
                Some(Token::Text(key)) => key,
                _ => return Err(UnknownReason::InvalidManifest),
            };
            if key.is_empty() || key.starts_with(['#', '[']) || key.chars().any(char::is_control) {
                return Err(UnknownReason::InvalidManifest);
            }
            let value = self.next()?;
            if depth == 1
                && let Some(slot) = fields.slot(&key)
            {
                let Some(Token::Text(text)) = value else {
                    return Err(UnknownReason::InvalidManifest);
                };
                if slot.replace(text).is_some() {
                    return Err(UnknownReason::InvalidManifest);
                }
            } else {
                // Consume unknown subtrees fully but do not use their contents as
                // AppState fields. This still checks their syntax and resource bounds.
                match value {
                    Some(Token::Text(_)) => {}
                    Some(Token::Open) => self.block(depth + 1, fields)?,
                    _ => return Err(UnknownReason::InvalidManifest),
                }
            }
        }
    }
}

#[derive(Default)]
struct Fields {
    app_id: Option<String>,
    state_flags: Option<String>,
    install_dir: Option<String>,
}

impl Fields {
    fn slot(&mut self, key: &str) -> Option<&mut Option<String>> {
        if key.eq_ignore_ascii_case("appid") {
            Some(&mut self.app_id)
        } else if key.eq_ignore_ascii_case("stateflags") {
            Some(&mut self.state_flags)
        } else if key.eq_ignore_ascii_case("installdir") {
            Some(&mut self.install_dir)
        } else {
            None
        }
    }
}

fn manifest(bytes: &[u8]) -> Parsed<Fields> {
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(UnknownReason::SizeLimit);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| UnknownReason::InvalidManifest)?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\t' | '\r' | '\n'))
    {
        return Err(UnknownReason::InvalidManifest);
    }
    let mut parser = Parser {
        rest: text,
        tokens: 0,
    };
    let Some(Token::Text(root)) = parser.next()? else {
        return Err(UnknownReason::InvalidManifest);
    };
    if !root.eq_ignore_ascii_case("AppState") || !matches!(parser.next()?, Some(Token::Open)) {
        return Err(UnknownReason::InvalidManifest);
    }
    let mut fields = Fields::default();
    parser.block(1, &mut fields)?;
    if parser.next()?.is_some() {
        return Err(UnknownReason::InvalidManifest);
    }
    Ok(fields)
}

fn decimal(field: Option<&str>) -> Parsed<u32> {
    let value = field.ok_or(UnknownReason::InvalidManifest)?;
    if value.is_empty()
        || value.len() > 10
        || !value.bytes().all(|b| b.is_ascii_digit())
        || (value.len() > 1 && value.starts_with('0'))
    {
        return Err(UnknownReason::InvalidManifest);
    }
    value.parse().map_err(|_| UnknownReason::InvalidManifest)
}

fn expected_folder(library: &str, install_dir: &str) -> Option<String> {
    // The manifest names one directory, never a path relative to a supplied library.
    if install_dir.is_empty() || install_dir.len() > 255 || install_dir.contains(['/', '\\']) {
        return None;
    }
    let bytes = library.as_bytes();
    let mut joined = if bytes.len() == 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\')
    {
        // A caller may explicitly select the root of a local drive as its library.
        library[..2].to_ascii_lowercase()
    } else {
        location_key(library)?
    };
    joined.push_str("\\steamapps\\common\\");
    joined.push_str(install_dir);
    location_key(&joined)
}

/// Assess caller-supplied UTF-8 Steam appmanifest bytes against an explicitly
/// selected library root (the parent of `steamapps`) and independently observed
/// folder metadata. `expected_app_id` must be a nonzero, caller-verified AppID;
/// no product IDs are built in, and filenames, display names and launcher paths
/// are never trusted as identity.
/// Only the conservative AppState subset documented in the installer README is
/// accepted. The exact flag value 4 is a candidate filter, not proof of a complete
/// installation. No I/O, filesystem identity, active session, or compatibility
/// check is performed. Never use this result as an authorization to write.
pub fn steam_appmanifest(
    bytes: &[u8],
    expected_app_id: u32,
    library: &str,
    folder: &SelectedFolder<'_>,
) -> SteamMatch {
    match assess(bytes, expected_app_id, library, folder) {
        Ok(result) => result,
        Err(why) => SteamMatch::Assessment(Discovery::Unknown(why)),
    }
}

fn assess(
    bytes: &[u8],
    expected_app_id: u32,
    library: &str,
    folder: &SelectedFolder<'_>,
) -> Parsed<SteamMatch> {
    let fields = manifest(bytes)?;
    let app_id = decimal(fields.app_id.as_deref())?;
    let state = decimal(fields.state_flags.as_deref())?;
    let dir = fields
        .install_dir
        .as_deref()
        .ok_or(UnknownReason::InvalidManifest)?;
    if app_id == 0 || expected_app_id == 0 {
        return Err(UnknownReason::InvalidManifest);
    }
    if app_id != expected_app_id {
        return Ok(SteamMatch::OtherProduct);
    }
    if state != 4 {
        return Err(UnknownReason::IncompleteInstall);
    }
    let expected = expected_folder(library, dir).ok_or(UnknownReason::InvalidLocation)?;
    let selected = location_key(folder.location).ok_or(UnknownReason::InvalidLocation)?;
    if expected != selected {
        return Err(UnknownReason::FolderMismatch);
    }
    Ok(SteamMatch::Assessment(classify(
        folder,
        Some(Storefront::Steam),
    )))
}

// Native discovery uses the same bounded grammar and emits only path hints. Preserve
// spelling here: lexical case folding is for the old supplied-byte comparison, not I/O.
#[cfg(any(windows, test))]
pub(super) fn manifest_path(bytes: &[u8], app: u32, library: &str) -> Parsed<Option<String>> {
    let fields = manifest(bytes)?;
    if decimal(fields.app_id.as_deref())? != app {
        return Ok(None);
    }
    if app == 0 || decimal(fields.state_flags.as_deref())? != 4 {
        return Err(UnknownReason::IncompleteInstall);
    }
    let dir = fields
        .install_dir
        .as_deref()
        .ok_or(UnknownReason::InvalidManifest)?;
    expected_folder(library, dir).ok_or(UnknownReason::InvalidLocation)?;
    Ok(Some(format!(
        "{}\\steamapps\\common\\{dir}",
        library.trim_end_matches(['\\', '/'])
    )))
}

#[cfg(any(windows, test))]
pub(super) const MAX_LIBRARIES: usize = 32;

#[cfg(any(windows, test))]
fn skip_value(parser: &mut Parser<'_>, value: Option<Token>, depth: usize) -> Parsed<()> {
    match value {
        Some(Token::Text(_)) => Ok(()),
        Some(Token::Open) => parser.block(depth, &mut Fields::default()),
        _ => Err(UnknownReason::InvalidManifest),
    }
}

/// Bounded modern `libraryfolders` numeric objects, and legacy numeric scalar paths.
/// Unknown fields are syntax-checked, never followed as file references. `apps` does not
/// establish a game identity: only the appmanifest's exact AppID and state filter do.
#[cfg(any(windows, test))]
pub(super) fn library_paths(bytes: &[u8]) -> Parsed<Vec<String>> {
    use std::collections::BTreeSet;
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(UnknownReason::SizeLimit);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| UnknownReason::InvalidManifest)?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\t' | '\r' | '\n'))
    {
        return Err(UnknownReason::InvalidManifest);
    }
    let mut p = Parser {
        rest: text,
        tokens: 0,
    };
    if !matches!(p.next()?, Some(Token::Text(root)) if root.eq_ignore_ascii_case("libraryfolders"))
        || !matches!(p.next()?, Some(Token::Open))
    {
        return Err(UnknownReason::InvalidManifest);
    }
    let mut indices = BTreeSet::new();
    let mut paths = Vec::new();
    loop {
        let key = match p.next()? {
            Some(Token::Close) => break,
            Some(Token::Text(k))
                if !k.is_empty()
                    && !k.starts_with(['#', '['])
                    && !k.chars().any(char::is_control) =>
            {
                k
            }
            _ => return Err(UnknownReason::InvalidManifest),
        };
        let value = p.next()?;
        if !key.bytes().all(|c| c.is_ascii_digit()) {
            skip_value(&mut p, value, 2)?;
            continue;
        }
        let index = decimal(Some(&key))?;
        if !indices.insert(index) {
            return Err(UnknownReason::InvalidManifest);
        }
        if indices.len() > MAX_LIBRARIES {
            return Err(UnknownReason::SizeLimit);
        }
        let path = match value {
            Some(Token::Text(path)) => path,
            Some(Token::Open) => {
                let mut path = None;
                loop {
                    let key = match p.next()? {
                        Some(Token::Close) => break,
                        Some(Token::Text(k))
                            if !k.is_empty()
                                && !k.starts_with(['#', '['])
                                && !k.chars().any(char::is_control) =>
                        {
                            k
                        }
                        _ => return Err(UnknownReason::InvalidManifest),
                    };
                    let value = p.next()?;
                    if key.eq_ignore_ascii_case("path") {
                        let Some(Token::Text(v)) = value else {
                            return Err(UnknownReason::InvalidManifest);
                        };
                        if path.replace(v).is_some() {
                            return Err(UnknownReason::InvalidManifest);
                        }
                    } else {
                        skip_value(&mut p, value, 3)?;
                    }
                }
                path.ok_or(UnknownReason::InvalidManifest)?
            }
            _ => return Err(UnknownReason::InvalidManifest),
        };
        let root = path.as_bytes();
        let drive_root = root.len() == 3
            && root[0].is_ascii_alphabetic()
            && root[1] == b':'
            && matches!(root[2], b'\\' | b'/');
        if !drive_root && location_key(&path).is_none() {
            return Err(UnknownReason::InvalidLocation);
        }
        paths.push(path);
    }
    if p.next()?.is_some() {
        return Err(UnknownReason::InvalidManifest);
    }
    Ok(paths)
}

#[cfg(test)]
mod native_source_tests {
    use super::*;
    #[test]
    fn library_paths_are_bounded_and_do_not_follow_subtrees() {
        let raw = br#""libraryfolders" { "0" { "path" "C:\\Games" "apps" { "271590" "42" "path" "D:\\Ignored" } } "2" "D:\\Other" }"#;
        assert_eq!(library_paths(raw).unwrap(), [r"C:\Games", r"D:\Other"]);
        for malformed in [
            br#""libraryfolders" { "0" { "path" "C:\\Games" "path" "D:\\Other" } }"#.as_slice(),
            br#""libraryfolders" { "0" "C:\\Games" "0" "D:\\Other" }"#,
            br#""libraryfolders" { "1" "\\\\server\\x" }"#,
            br#""libraryfolders" { "1" "C:\\Games\\.." }"#,
            br#""libraryfolders" { "1" "C:\\Games" } "trailing""#,
        ] {
            assert!(library_paths(malformed).is_err());
        }
        assert!(library_paths(&vec![b'x'; MAX_MANIFEST_BYTES + 1]).is_err());
    }
    #[test]
    fn manifest_path_keeps_original_spelling_without_attribution() {
        let manifest =
            br#""AppState" { "appid" "123" "StateFlags" "4" "installdir" "Fixture Game" }"#;
        assert_eq!(
            manifest_path(manifest, 123, r"C:\Games").unwrap().unwrap(),
            r"C:\Games\steamapps\common\Fixture Game"
        );
        assert_eq!(manifest_path(manifest, 124, r"C:\Games").unwrap(), None);
    }
}
