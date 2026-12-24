# gge-installer: read-only installation evidence

The original supplied-byte parsers remain pure. P03.1 adds an actual bounded Windows
read-only discovery and selected-folder preflight path. No code enumerates drives,
executes launchers, modifies registry/game/package files, identifies a live story
session, installs, repairs, uninstalls or grants permission to attach to a game.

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
The supplied-byte parser is one component of the integrated P03.1 flow below.


## P03.1: actual local Windows discovery and preflight

`discovery::discover_windows()` inspects only fixed source locations; the local
caller can present the returned candidate paths and source hints for explicit
selection. `discovery::manual_candidate(path)` is a single local-folder fallback.
Each candidate pins and records directory identity, and `inspect::preflight_selected`
reopens that identity. No launcher commands, network, arbitrary drive crawl,
registry enumeration, caller-provided production identity, or text/path-based
license inference. Reports contain only static reason keys and observed shapes,
not private paths, raw manifest/registry values, resource strings or process IDs.
The candidate path is available specifically for local selection, not telemetry.

Source evidence:

- Steam: read fixed HKCU Valve `SteamPath`/HKLM `InstallPath` in bounded views,
  then `steamapps/libraryfolders.vdf` (up to 32 libraries, bounded existing
  KeyValues grammar) and the two exact appmanifest files. [Valve's Legacy
  storefront](https://store.steampowered.com/app/271590/Grand_Theft_Auto_V_Legacy/)
  identifies app 271590 and [Enhanced storefront](https://store.steampowered.com/app/3240220/Grand_Theft_Auto_V/)
  identifies 3240220. Their local appmanifest remains an unauthenticated path/AppID
  hint, not executable edition, build, ownership or installation authorization.
  The selected game subdirectory is opened beneath the pinned library and its
  identity compared with the independent exact path. Malformed, duplicate,
  incomplete, remote, alias and over-limit sources fail closed.
- Epic: [Epic's own launcher documentation](https://dev.epicgames.com/documentation/en-us/unreal-engine/academic-installation-of-unreal-engine)
  identifies `ProgramData/Epic/EpicGamesLauncher/Data/Manifests` as the `.item`
  directory; at most 128 entries, 64 KiB per item. No official verified GTA
  product-ID triple is configured. A fixed executable *name* narrows relevant
  location hints; neither that field nor the display name is executable
  identity, and nothing is executed. An Enhanced executable-name hint is preserved
  separately and conservatively refused even if the actual file is Legacy-shaped.
  The existing supplied-byte exact tuple
  parser remains independently available for a verified contract. Unrelated or
  incomplete/invalid items cannot establish a trusted storefront.
- Rockstar: narrow fixed local registry `InstallFolder` hints (32-/64-bit views)
  and the [Rockstar-documented default location](https://support.rockstargames.com/articles/3NbgU5VkopOuPjbRH1wT8p/how-to-perform-a-clean-install-of-grand-theft-auto-v-on-pc).
  No verified private registry or commercial manifest identity contract is
  configured, so these remain location hints only; no invented commercial
  product identifier or parser. Changed/custom unsupported layouts can use the
  explicit selected-folder fallback.
- The registry reader accepts bounded exact REG_SZ only, no environment expansion;
  the ProgramData / Program Files paths use the fixed Windows known-folder API.
  Source failures are typed separately from candidate observations. Duplicate
  candidate directory identities retain source labels rather than auto-selecting.

Native observation pins a fixed local drive path's exact existing directory
components, rejects reparse points, case/short-name aliases, nonregular objects,
extra hard links and changing identity; checked file handles never imply ownership.
Only fixed discovery directory hints may resolve unique ordinary Windows case
spelling via bounded actual names and equivalent path identities; duplicate,
case-sensitive mismatch, reparse and short aliases still refuse. The resulting
canonical path is reopened strictly for selection and all payload/target checks.
The version observation reads actual bounded x64 PE32+ header/resource and native
fixed version data (four-part build, not a filename/manifest buildid). [Windows' version API](https://learn.microsoft.com/en-us/windows/win32/api/winver/nf-winver-getfileversioninfoexw)
may return localized version strings from corresponding MUI resources; these
untrusted strings never establish commercial executable identity. A possible
Enhanced source/file is a refusal; a Legacy-shaped executable is not proof of a
reviewed edition/build. Fixed game-file presence checks (`update/update.rpf`,
`x64a.rpf`) are conservative checks, not a complete commercial build file list.
Fixed third-party proxy/loader/configuration/directory markers are observed, never
removed or interpreted as coexistence. An existing `gge/` namespace has no ownership
proof and blocks a new plan. File locks, unavailable evidence, bounded process
name snapshot and actual free bytes are independent reasons for refusal; the
snapshot is not proof that no renamed/unknown process exists or that another
process cannot launch later. Space reserve is a conservative engineering bound,
not transaction/backup sizing or a GTA measurement. No write permission probe.

`package::verify_release` is the actual signed package reader. The package root has
only `release-manifest.json`, raw detached 64-byte `release-manifest.sig`, and the
signed `gge/**` files and necessary ancestor directories. Manifest JSON has closed,
compact canonical field order `schema_version,kind,key_id,release_version,assets`,
with per-asset `path,bytes,sha256`; ordered paths, no case/prefix aliases, at most
128 assets, 128 MiB per asset and 512 MiB total. The exact raw bytes are verified by
strict Ed25519 against a separate fixed source-controlled release trust catalogue;
key_id is the lowercase SHA-256 fingerprint, not a key supplied by the package.
Pinned complete inventory, lengths and streamed SHA-256 are checked against the
signed bytes; extra/missing/linked/changed payload refuses. The package inventory
also requires bounded native by-handle [FileStreamInfo inspection](https://learn.microsoft.com/windows/win32/api/winbase/nf-winbase-getfileinformationbyhandleex)
of its root, directories, and files: named NTFS alternate data streams (including on metadata) and unavailable
or malformed stream enumeration refuse, even if the unnamed payload bytes match the
signed digest. This is a package-specific read-only snapshot; discovery/game root
observations do not assert signed-package completeness. A later transaction must
revalidate and copy only verified intended bytes, not propagate unverified streams.
The production key catalogue is intentionally empty, no fixture key or override
ships. A verified package would still provide only read-only evidence, never
authority to install.

The production selected-folder entry returns static storefront source hints separately
from unverified storefront/edition/build status and typed file/space/lock/process/
foreign-marker/package/ownership observations and refusals.
There is no approved commercial build/storefront/adapter or release key, no trusted
ownership receipt, and therefore no production eligibility/installation token.
`preflight::plan` retains its existing pure supplied-evidence API. A compile-time
unit-test-only fixture policy drives the *same* native selected-folder orchestration
with exact synthetic PE version resources and a separate signing key; only an
actually empty, new private fixture namespace can yield read-only `New` decisions.
All real install/backup/repair/uninstall/transaction actions are later cards.

Windows CI fixtures use uniquely owned temporary directory/registry sources, all
three storefront paths (Steam VDF+ACF, Epic exact fixture `.item`, Rockstar fixture
registry path), actual PE resource observations, signed package verification,
manual selection, wrong identity/Enhanced/missing files, real alias/hard-link/
junction/locked paths, bounded process snapshot and low-space threshold, foreign
marker/namespace and wrong signature/digest; before/after fixture content inventory
is unchanged. These are native installer-level fixture results, not a test of a
commercial GTA installation, licensing, runtime, FPS, real release credentials or
actual installation. Windows `cargo test --locked -p gge-installer` exercises this
entry; no GTA installation needed.
