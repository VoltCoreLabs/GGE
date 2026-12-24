# gge-installer: read-only installation evidence

The caller supplies manifest bytes and independently observed folder metadata;
this crate cannot enumerate drives, execute launchers, discover active sessions,
resolve filesystem identity, or write game files.

## P03.1c: supplied Steam appmanifest

`discovery::steam_appmanifest(bytes, expected_app_id, library, folder)` reads a
conservative UTF-8 subset of Steam's text KeyValues (`.acf`) format. The caller
must independently verify the nonzero AppID, choose the library root (the parent
of `steamapps`) and observe the selected folder's edition and four-part executable
build. The parser does not ship commercial IDs, derive one from a filename, or
infer a build/edition from display names, `buildid` or launcher paths.

- One quoted `AppState` root, quoted keys and values, braces, ASCII whitespace
  and `//` comments between tokens; an optional leading UTF-8 BOM is accepted.
  Quoted escape sequences are restricted to backslash, quote, n/r/t. Unquoted
  tokens, includes, base files, conditionals, malformed escapes, raw controls
  (except whitespace between tokens), and trailing documents are rejected.
- At most 64 KiB of input, 4,096 bytes per raw quoted token, 4,096 tokens and
  16 nested objects including the root; limits fail closed. Direct root keys
  `appid`, `StateFlags`, `installdir` must be present once each (ASCII
  case-insensitive matching); key values must be scalars. Unknown subtrees and
  fields are syntax-checked but not used for attribution, even if they contain
  the names of required fields.
- Canonical unsigned decimal AppID and StateFlags are bounded to u32. An
  unrelated AppID is ignored. Only exact StateFlags `4` passes the candidate
  filter; mixed flags, updating and unknown state values do not. The local
  manifest is not authenticated, and this is a deliberately narrow heuristic,
  not a claim to implement Steam's complete private installation-state schema.
- The install directory must be one safe Windows path component and the result
  must lexically match the independently selected folder beneath
  `<library>\steamapps\common\<installdir>`. Matching uses existing local-drive
  path restrictions, slash normalization and ASCII case folding; it refuses
  traversal, UNC/device/ADS names, DOS devices and ambiguous short names. A root
  directory may be supplied as the library; selected folder evidence is still
  mandatory. A lexical match is **not** filesystem identity, reparse-point
  validation, containment proof, licensing or authority to write. In particular,
  ASCII case folding cannot establish identity for case-sensitive directories.
- Only independently observed Legacy edition and a nonzero executable build
  produce a `LegacyCandidate` with the Steam storefront. Enhanced remains
  unsupported; unknown edition/build stays unknown. Results contain no raw
  paths, manifest text or launcher commands.

Source context (no upstream parser code copied): [Valve's KeyValues text
format notes](https://github.com/ValveSoftware/source-sdk-2013/blob/master/src/public/tier1/KeyValues.h)
and the separate [Steamworks ISteamApps API](https://partner.steamgames.com/doc/api/ISteamApps)
for installation and directory queries. This implementation makes no call
to Steamworks or a launcher; those references do not certify appmanifest flags.

Synthetic tests: `cargo test --locked -p gge-installer --test steam_discovery`.
They do not prove a particular real Steam installation, license, GTA build,
automatic discovery, install/repair/uninstall or attachment to a game.
P03.1 remains partial.
