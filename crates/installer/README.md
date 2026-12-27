# gge-installer: read-only preflight and gated transactions

The original supplied-byte parsers remain pure. P03.1 adds an actual bounded Windows
read-only discovery and selected-folder preflight path. P03.2 adds a separate
fixture-verified native transaction engine with production authorization closed.
No code sweeps drives, executes launchers, modifies storefront registry metadata,
identifies a live story session, or grants permission to attach to a game.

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
P03.1 itself remains read-only. The separately gated P03.2 transaction engine
below does not convert its positive fixture preflight plan into a production token.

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


## P03.2: native Windows immutable-generation transaction engine

The production `transaction::execute` entry uses the same compiled native state
machine as the unit-test-only signed fixtures. Authorization first reopens the
selected candidate by exact directory identity and re-observes the Legacy-shaped
PE/build, expected files, foreign graphics markers, recognized process names,
locks and space. The reviewed commercial identity/adapter and production release
signing catalogue are still empty; therefore **no production operation writes to
any selected game folder**. The fixture identity/signature policy and fault hooks
are not compiled into production. There is no launcher, game injection, installer
UI, elevation or real release credential in this card.

### Layout and ownership contract

The signed manifest keeps one logical `gge/<tail>` path, but the transaction layout
is deliberately generation-based, not a mutable DLL overlay:

- `gge/generations/gNNNN/<tail>` is the physical, immutable owned payload of a
  signed generation. No loader currently consumes this layout. A future approved
  adapter must resolve logical paths through the active verified receipt; the
  resolver is a finite local observation, not permission to load executable code.
- `gge-install-state/identity.json`, `lock.bin`, `rNNNN.json` and `tNNNN/` form
  the bound root owner, exclusive per-root lock, append-only canonical receipts
  and operation journal. Each install UUID is distinct per pinned game root;
  the lock identity, game build, control identity, exact signed manifest/key/
  release version and every owned file/directory identity, size and digest are
  checked. An unowned `gge` or control namespace is refused before bootstrap.
- An operation first creates only private empty stage directories/attempt pool/
  flat empty directory slots under `tNNNN/`. The durable Intent binds every native
  directory ID, desired signed release, prior receipt digest and operation CAS.
  No live directory/file mutation precedes durable Prepared. A claimed empty
  asset attempt binds its exact native ID before any signed bytes are written;
  only verified complete bytes are published no-clobber to the stage leaf. Each
  stage file is verified again during leaf publication. Empty directory moves
  are by exact handle in parent-first order, then stage-to-live file moves by
  exact identity; the exact source is rechecked empty immediately before its native rename, and the target must be absent. A hostile concurrent child addition inside private state can still race the kernel call; post-move verification reports uncertainty and preserves rather than deleting anything. No atomic empty-plus-rename guarantee or target overwrite is claimed.
- The three immutable phase records (Published, Verified, Cleaned) are not a
  receipt. A separate exact receipt is appended only after actual complete
  managed inventory verification, empty staging cleanup, and another process
  snapshot. Existing payload files are pinned without write/delete sharing;
  directory identity pins deny delete sharing but permit the kernel destination
  write reopen required for cross-directory publication. Exact directory identity,
  attributes, entries and file seals are rechecked through append/readback and
  postcheck; the canonical owner marker and its observed native seal plus the complete prior receipt/journal are rechecked before append and on readback. Any drift after potential receipt
  publication reports uncertainty, not success. User sibling data is not read
  or removed by the managed inventory.

`Expected::Revision` binds the unique install ID to the expected committed
revision; the explicit Install/Update/Repair/Rollback/Uninstall/Recover enum has
no arbitrary command, source URL or generic destination. Initial install only
accepts an uninitialized root. Same exact signed release with intact active files
is a true no-op (no new receipt/generation). An ordinary update is strictly newer
numeric version; equal-version different signature/digest and downgrade refuse.
Previous complete generations are retained, and explicit Rollback re-verifies
and selects the previous generation by a new append, not a file overwrite.
Repair creates an entirely new generation from the exact same authenticated
release when owned files/subdirectories are genuinely absent, retaining explicit
missing evidence in the old immutable generation. Modified/replaced present files
refuse; no automatic overwrite or restore of user-modified data is authorized.
Uninstall verifies and removes only known unchanged owned payloads in **all**
active/retained generations, including known absent assets as absence. Foreign
entries, aliases, alternate streams, hard links and modified/replaced files refuse.
No recursive tree deletion. Uninstall retains minimal owner/lock/canonical receipt
and journal history, empty owned `gge` and `gge/generations` parents, and bounded
attempt claim/prefix metadata (including explicitly abandoned zero-byte unowned
artifacts); no signed active/inactive/staged payload remains. User-local profiles,
cache and other siblings outside managed generations stay untouched. Reinstall
uses the same root-bound install UUID and monotonic tombstone CAS, not an implicit
reset of history.

### Recovery and limits

Recovery is explicit and reopens the exact local state under its persistent
exclusive lock (no stale-lock deletion). Known complete Intent/Prepared/phase/
receipt records are canonical and digest-linked; a pending record can only be
published if its bytes are exactly the deterministic expected record. Incomplete
known prefixes remain untouched, and a bounded new no-clobber slot is used.
A finalized record cannot coexist with a complete pending duplicate; pending-only slots may contain at most one complete terminal record. An exact owner-only genesis can be completed on reopen. A private bootstrap cut
before durable owner/Intent, with no identity proof, is an explicit ambiguous
refusal and leaves live files untouched. Same applies to unexplained record bytes,
foreign identity or an exhausted retry bound. Neither a hash match nor a path
alone adopts an unclaimed file. Unclaimed empty attempt objects are explicitly
marked abandoned and preserved, never moved/deleted; claimed partial signed
prefixes are rechecked against the actual signed bytes, then retried in a fresh
bounded slot or promoted only when complete. A changed or unknown prefix refuses.
Source may be required again for unfinished stage bytes; it must be the same
exact authenticated manifest. Once Prepared is durable, source/destination sides
are reconciled using exact preclaimed directory/file IDs and digests, including
repeated interruption during recovery or uninstall. Receipt publication never
silently rolls back or recreates history. An uncertain result requires a new
status/recovery check rather than blindly repeating a mutation.

The native writer requires an actual local NTFS root, excludes system/drive roots,
checks pinned parent identities at each by-handle no-clobber mutation, refuses
unsafe paths/links/ADS and checks real free space. Space reserve is 64 MiB plus
signed payload bytes to stage; a bounded one-asset buffer (up to 128 MiB) is used
for exact prefix comparison, not a game-memory measurement. No whole-file copy
preserving unsigned ADS. The transaction has a conservative record/directory
budget **before** creating control/operation layout: at most 256 directories per
generation, eight retained generations, 32 committed revisions (the last is reserved exclusively for uninstall), 1 MiB canonical
record limit and four private retry slots per record/asset. An aggregate conservative 24,000-entry control budget is below the native 32,768-entry/10 GiB tree limits; each new operation reserves all worst-case bounded attempt/record metadata plus terminal uninstall headroom. A package valid for
read-only P03.1 may exceed this narrower transaction budget. Exhaustion refuses without pruning; terminal revision 32 allows a safe exit with no payload, repeated uninstall is a no-op, and reinstall is refused at that cap. Safe journal rotation/explicit external archival is required before production release. These controls address ordinary concurrent edits and process
interruption, not an administrator or hostile same-user arbitrary deletion/
rewriting of all local state; there is no protected external monotonic counter.
Process-name snapshots cannot exclude a renamed process or a subsequent launch.
Physical power-loss durability and real commercial GTA installation/release
acceptance are not claimed.

The Windows test entry is `cargo test --locked -p gge-installer`. Real owned temp
fixtures exercise signed N/reinstall/N+1/update/rollback/repair/uninstall/reinstall,
root CAS and copied/corrupt receipt, source/retained/staged identity/hash/ADS/lock/
foreign failures, actual recognized-name process refusal, pristine game/third-party/
user-profile/cache hashes, and actual separate child termination/reopen through
bootstrap, claimed stage bytes, pending records, staged empty directory publication,
file publication, verify/cleanup/receipt and repeated recovery. Deterministic denied
write/space checks are injected fixture failures, not measured ACL/zero-disk
conditions. Native process-cut results require the normal Windows CI; local portable
codec tests and cross-target type/lint checks are not a substitute. No actual game,
FPS, release signature, Setup.exe, or Manager uninstall UI claim follows from these
fixtures.

## P03.3 provisional embedded-package codec (not full Setup)

`embedded::verify_embedded_release(&[u8])` checks a bounded, deterministic
in-memory envelope: eight ASCII bytes `GGEEMBED`, u16 little-endian version 1,
u32 little-endian manifest length, exact signed canonical manifest, raw 64-byte
signature, and signed asset bytes concatenated in canonical manifest order. No
archive, compression, second filename/length grammar, additional key, trailing
bytes, or arbitrary path. It uses the existing production Ed25519 catalogue and
returns immutable zero-copy asset views only after every declared length and
SHA-256 matches. The production catalogue is still empty: a valid test package
cannot be authenticated by this public API. The envelope's bytes do not confer
ownership or installation authority; actual staging and game authorization
remain separate and must reverify their exact native inputs.

Windows-only `embedded::build_embedded_release(&NativeRoot)` is a read-only
builder. The existing pinned package opener verifies the metadata and exact
source inventory; an allocation is reserved only after the signed bounded size
is known. The builder streams signed files from those same held handles into a
bounded memory sink, requires the existing native final source recheck, and
reverifies the completed envelope. It writes no files and exposes no target,
trust override or generic installer command. Its full-payload memory use is
bounded by the existing 512 MiB asset cap plus the 64 KiB manifest and fixed
header/signature; the runtime verifier borrows the payload rather than copying it.

Portable unit vectors check deterministic ordering, empty assets, exact raw
signed metadata, malformed/version/truncated/trailing data, size/alias/order,
signature and same-length digest mismatch, and strict production refusal with a
fixture key. Windows-native fixtures use the existing private test signer and
actual pinned source files, stable readback, extra-file drift, changed bytes and
named streams, including file/directory stream insertion attempted only after
source pinning (either actual drift refusal or native sharing/access refusal
with post-pin stream creation proved). No test trust path is exported in production. This slice is not
Setup.exe payload wiring, a trusted commercial package, an actual installation,
clean consumer Windows verification or P03.3 acceptance.

### SDK-free read-only consumer artifact preflight (provisional)

The existing native release-copy Authenticode observer keeps its hosted-only
v1 argument mode/receipt and the real build-side SDK FXC / `mt.exe` gates.
The already-built `qualify_native_release.exe` additionally offers an explicit
Windows consumer mode that uses only the selected ordinary local artifact and
Windows system trust, without invoking Cargo, a compiler/SDK, `mt.exe`, or the
selected executable. Build the observer on the reviewed release work machine;
copy the tool and separately obtained exact expected artifact identity to the
consumer environment. The following is the argument format, not a production
release/hash or invitation to run an untrusted release:

```text
qualify_native_release.exe --consumer-preflight <absolute selected directory> manager|setup <major.minor.patch.build> <decimal bytes> <lowercase SHA-256>
```

The selected directory must contain the one exact role leaf `gge-manager.exe`
or `Setup.exe`. The existing pinned ordinary-file/ancestor, no alias, ADS,
full expected SHA-256/size, exact role and neutral PE version observations are
retained. A separate raw, bounded PE resource reader, on that same retained
file, admits a numeric RT_MANIFEST type 24 / name 1 / single numeric language
and a single physically backed <=64 KiB data entry. Ambiguous IDs/languages,
named alternatives, overlapping/cyclic directory/data ranges, invalid RVA,
unsupported codepage, malformed certificate table framing and oversized or
unreadable data fail closed. A present physical certificate table must contain
exactly one framed WIN_CERTIFICATE record; another record or trailing data
refuses before native trust observation (provider-selected or secondary
signature metadata is not evidence of physical table cardinality). Only the exact embedded resource is inspected;
no external manifest lookup or target image/module load. Unrelated resource
payloads are not interpreted by this narrow reader. Strict XML 1.0 UTF-8
(optionally BOM) parsing prohibits DTD/external entity resolution, limits nodes,
requires one exact asm.v1 assembly and asm.v3 trustInfo/security/
requestedPrivileges/requestedExecutionLevel with unqualified **asInvoker** and
**uiAccess=false**, and refuses unknown/duplicate/decoy nodes/attributes. Known
optional GPUI compatibility, Windows settings and common-controls dependency
sections are checked by expanded namespace and exact admitted semantics.

The manifest bytes and SHA-256 are observed across both the pre- and
post-WinVerifyTrust exact pinned-file checks. `WinVerifyTrust` remains the
existing cache-only/no UI/no network retrieval native trust observation,
including raw VERIFY/CLOSE, unique signer and secondary-signature status. A
closed v2 consumer JSON receipt reports role, version, byte length, digest,
manifest ID/language/length/digest/privilege fields, embedded certificate-table
presence, raw trust result and publisher disposition, with `install_authorized=false`. Unsigned, unapproved,
unknown, multiple-signature or failed provider status yields a nonzero exit
(after receipt if a native observation actually completed); even a future cached
publisher match cannot approve an image without an embedded certificate table.
Malformed identity
or manifest refuses before any trust observation. The production publisher
allowlist is **empty**; this tool does not authorize a release, sign, install,
launch, update certificates, or grant game-folder write authority. It does not
claim all possible external Windows launch policy has been evaluated. The
ordinary hosted development SDK/build proof remains separate. No positive
approved signed production release or actual clean Windows without SDK has
been demonstrated by these authored checks.

### Selected-root graphics conflict summary (read-only)

The existing selected-root P03.1 preflight and transaction-gate observation
use the **same 11 fixed names** as before (`d3d11.dll`, `dxgi.dll`,
`dinput8.dll`, `d3d9.dll`, `ReShade.ini`, `ReShadePreset.ini`, `enblocal.ini`,
`enbseries.ini`, `ScriptHookV.dll`, `reshade-shaders`, `enbseries`). No additional
scan, content inspection of those mod-marker files, load, or mutation is
introduced. `Inspection::graphics_conflicts()` projects the exact observations
into graphics proxy names (which cannot identify ENB or ReShade), ReShade and
ENB naming hints, other loader naming hints, and a separate `gge` namespace
state. Each fixed name retains its actual state and grouped present, definitely
absent and unknown counts. Unknown includes locked, aliases/links, empty
ordinary marker files, nonregular, unavailable or incomplete observations.
Existing nonmissing marker blockers and ownership refusals are preserved.
Only a complete Legacy-shaped selected root (ordinary expected file presence,
no Enhanced hint), all 11 exact names definitely absent and the `gge` namespace
absent can say *no known names observed*. This is not a full mod inventory,
commercial build, loader identity, game-active state, compatibility clearance,
or transaction token. A replaced/unavailable root, non-Legacy or incomplete
root, unknown marker or present/unproven GGE namespace remains Unknown even
when actual positive naming hints are also visible. No third-party file is
removed, replaced or disabled; game installation remains unavailable.
