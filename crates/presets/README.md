# gge-presets: local preset interchange

P02.4a is a bounded **data codec** for Legacy. Importing supplies local editing intent only. It does not open files, inspect an installation, check hardware, change the game or imply that an engine accepted a setting.

A sample **format**, not a signed/default package or a performance measurement:

```json
{"schema_version":1,"preset_name":"Natural · вечер","look":"natural","master_enabled":true,"quality":{"tier":"balanced","mode":"adaptive","target_extra_gpu_ms":1.5,"max_vram_mib":400}}
```

- **look** chooses image style; **quality.tier** chooses a rendering budget. Names overlap intentionally (both sets have “performance”); they are different types. Neither determines support for a particular effect.
- **target_extra_gpu_ms** explicitly requests additional GPU milliseconds per frame, finite, greater than zero and at most 1,000 (a codec sanity ceiling of one second; not a hardware recommendation). **max_vram_mib** is an explicit positive unsigned 32-bit MiB limit, not measured memory.
- A preset name (≤96 UTF-8 bytes) is a display label. Do not construct filesystem paths from it even after validation. The codec rejects empty/padded names, separators, path metacharacters, controls and directional formatting controls. It preserves ordinary non-Latin names.
- Input is at most 16 KiB, UTF-8 JSON with one complete root object, explicit required fields and a supported schema version. Unknown v1 fields, duplicates, unknown enum values, non-finite/out-of-range/wrong-type numbers and trailing data are rejected. The exporter uses compact UTF-8 JSON and stable struct-field order; this is **not** JSON canonicalization for signatures.
- Version 1 does not contain effect parameters. An input claiming version 1 with additional settings is still rejected, never silently dropped. Version 2, migration and the local catalogue are described below; live runtime revision/ACK remains a separate contract. Enhanced is not a supported target.

## P02.4b: local store for the active preset (Windows / Linux)

The caller owns a local, access-controlled application-data parent. It supplies **no preset filenames**. Create a fresh fixed child, retain its generated identity with the app, and pass that identity on reopen. A foreign/existing directory is never taken over. Parent components must be real directories, not symlinks/junctions. Parent renaming is pinned by directory handles on Windows; Linux traverses relative to pinned directory descriptors. Windows accepts only absolute local drive paths. Do not treat local same-user tampering or an untrusted/network filesystem as a supported deployment.

A validated preset is sealed together with store ID and revision. A writer reserves a same-directory staging slot with exclusive creation, writes/syncs/closes, reopens and compares the bytes and decoded preset, then publishes an **immutable** revision with one no-clobber hard link. Two processes with the same expected revision cannot both win. Publication changes the *logical current version*: no mutable JSON filename is replaced. Reads choose a contiguous validated history or report corruption; a previous good revision can be requested explicitly. No live engine state is implied.

This first version never unlinks or truncates anything (including stale/foreign staging files). One store has at most 128 revision names and 256 staging names, each bounded to 16 KiB plus a small envelope. Staging and committed names alias the same payload. Once full, it refuses rather than destroying history; compaction and in-place damaged-store repair are future work. The managed identity receipt, bounded catalogue and explicit migration/rollback are described below. An interrupted initial creation may leave an unusable directory; it is not forcefully reinitialized. File ownership markers are identifiers, not authentication against a party with access to private application data.

The flush receipt is platform-specific: Linux syncs the file and containing directory and requires local hard links and usable procfs. Windows confirms a synced file and visible no-clobber link on a supported local filesystem, **not power-loss-safe directory metadata**. If metadata sync fails after publication, re-open and inspect; never resubmit blindly. Process termination tests exercise process interruption, not physical power loss.

## P02.4c: managed identity and reopen

Call `Store::open_managed` with an **existing**, trusted, local application-data
parent (same restrictions as the explicit identity API). The parent contains a
fixed, versioned `gge-preset-owner-v1` receipt with one canonical lowercase v4
UUID, and at most 16 fixed staging names. A first caller stages, flushes, closes,
reads back and publishes the receipt with a single no-clobber hard link. Only the
process that wins publication may exclusively create the fixed history child
with that identity. The receipt and child are operated on through the same pinned
parent. A concurrent caller may open the completed winning store or receive a
failure while initialization is incomplete; it never creates another identity.

Reopen validates the receipt, the child ownership marker and bounded contiguous
revision history. It never adopts a pre-existing unmanaged child, guesses an
identity from its contents, replaces files, or recreates missing history. A
malformed or mismatched receipt, missing child after receipt publication, incomplete
bootstrap, or detected corrupt history remains explicitly unavailable; manual
inspection/repair is a separate task. An interrupted attempt **before** receipt
publication can try a new unused staging name on a later explicit call. Staging
names are never removed or truncated; exhaustion refuses safely. A retained
receipt is an ownership identifier, not authentication against same-user tampering.

Old `Store::create`/`Store::open` and revision file formats are unchanged; an
unmanaged store is not implicitly migrated. The previous revision CAS, last-good
explicit reads and platform-specific durability guarantees are preserved. Process
interruption tests are not proof of physical power-loss safety; a valid contiguous
history cannot detect deliberate tail deletion by a party with access to private
application data. Removing both the receipt and entire history child is likewise
indistinguishable from a fresh parent.
The managed identity receipt itself does not migrate or repair data. The local
catalogue uses it as described below; compaction and runtime application remain separate.

## P02.4: strict schema v2 and catalogue

`Preset::from_json` accepts exactly versions 1 and 2, retains the actual version on
normal load/export, and rejects future versions explicitly. Version 1 keeps its
original field order and strict shape. `migrate_v2` is an explicit pure operation:
all original common fields (name, look, master request and quality/budget) are
preserved, and every new effect request is disabled. Save migrations as separate
revisions, not replacements of old files. Neither migration nor a local edit is
an engine apply.

Example v2 **local intent**, with every new effect disabled:

```json
{"schema_version":2,"preset_name":"Natural","look":"natural","master_enabled":false,"quality":{"tier":"balanced","mode":"adaptive","target_extra_gpu_ms":1.5,"max_vram_mib":400},"effects":{"post":{"enabled":false,"tone_mapping":"auto"},"ao":{"enabled":false,"intensity":0.0},"ssgi":{"enabled":false,"quality":"low"},"skylight":{"enabled":false},"reflections":{"enabled":false,"quality":"low"},"contact_shadows":{"enabled":false},"fog":{"enabled":false},"clouds":{"enabled":false,"coverage":0.0},"water_wetness":{"enabled":false},"materials":{"enabled":false},"weather":{"enabled":false,"phase":"day","weather":"clear"}}}
```

All objects and listed fields are required; unknown or duplicate fields, positional
arrays, wrong types, malformed or non-finite numbers, oversized documents and
invalid names fail closed. There are no path, program, arbitrary shader, free-form
parameter, or remotely fetched asset fields. A profile identity is not a display
name, and a display name is never a path. Units and choices are deliberately
conservative codec conventions (not measured GTA performance or invented numeric
requirements from the illustrative specification example):

| Effect | Key | Closed local intent beyond `enabled: bool` |
| --- | --- | --- |
| G01 post-processing | `post` | `tone_mapping`: `auto`, `neutral`. Not an HDR10 or active tone-map claim. |
| G02 ambient occlusion | `ao` | normalized finite `intensity`: 0 through 1 inclusive; no units of distance or brightness implied. |
| G03 SSGI | `ssgi` | `quality`: `low`, `medium`, `high`, a request only. |
| G04 skylighting | `skylight` | toggle only until proven environment/normals contract and parameter design. |
| G05 reflections | `reflections` | `quality`: `low`, `medium`, `high`, a request only. |
| G06 contact shadows | `contact_shadows` | toggle only, proven lights required. |
| G07 volumetric fog | `fog` | toggle only, proven depth/transparency required. |
| G08 clouds | `clouds` | normalized finite `coverage`: 0 through 1 inclusive, not a percent or timing measurement. |
| G09 water/wetness | `water_wetness` | toggle only, proven surfaces/materials required. |
| G10 materials | `materials` | toggle only, proven masks/integration required. |
| G11 weather/time | `weather` | `phase`: `dawn`, `morning`, `day`, `sunset`, `evening`, `night`; `weather`: `clear`, `overcast`, `rain`, `storm`, `fog`, `snow`. Manual visual intent only, never changes the game's weather/time. |

`effect_intent` reports the raw toggle; `production_gate` separates it from the
master request, availability evidence and eligibility. Production has **zero**
verified Legacy effect capabilities: an effective request reports unavailable,
a disabled request off, and **no** result reports applied. Standalone SM5 lab
fixtures do not certify a game capability. Budget fields remain requests, not
physical timings/VRAM, and no FPS is fabricated. Future verified effect parameters
need deliberate schema/contract work; unsupported knobs are refused, not dropped.

### Built-ins and custom profiles

Natural (the initial selection), Cinematic and Performance are verified bundled
v2 JSON templates, not downloaded presets. The compiled-in expected SHA-256 must
match the exact bytes before strict decoding. They start master/effects off; the
budget/look controls are separate intent choices, not a hardware recommendation.
Built-ins are immutable. Updating the program does not overwrite custom profiles
or the selected revision. A verified Natural template is selected only when
explicit initialization sees a genuinely empty current history.

The local catalogue contains at most 32 custom UUID identities, each retaining a
separate original/current validated preset and a stable profile ID independent of
its display label. Create clones Natural; duplicate copies a source as a new
identity; import accepts only bounded user JSON as a new custom (v1 stays v1 until
explicit migration). Rename changes the current display label only; save edits
current intent at its existing schema version, not the original or another
profile; migrate changes current v1 to v2 explicitly; export returns the same
user JSON format; compare displays original/current; reset restores original
values while retaining the current label and migrated schema; reset-effect copies
only that effect from original. Selection is an explicit persisted change. No
ordinary save can remove other profiles or mutate their originals.

### Persistence and recovery

The existing managed receipt and history namespace are preserved. Legacy single
preset records remain readable in their original version. Catalogue snapshots use
a distinct internal bounded versioned record (not a second user import format),
validated selected ID and ordered custom original/current JSON copies. The record
binds the exact immutable generation of all three verified built-ins using a
domain-separated SHA-256 digest; a mismatch fails closed rather than silently
reinterpreting old history. A future changed bundle needs a retained decoder or
explicit copy migration. Migrate the
existing active history into a new catalogue revision only on explicit request;
never seed a default over it. Existing single-preset APIs still operate on old
records but refuse catalogue records rather than discarding other profiles.

`save_catalog` validates all profiles and their retained original snapshots,
stages/syncs/reads back and publishes only by the original no-clobber revision CAS.
The internal envelope is bounded (32 pairs of at most 16 KiB documents plus small
identity/length records), with the same bounded revision/staging counts. An older
valid full record can be restored by explicit CAS rollback: a *new* immutable
revision is appended, previous bytes remain untouched. No silent downgrade,
rollover/compaction or in-place history repair. A corrupt current history blocks
normal writes; an existing-only read-only `RecoveryReader` validates the managed
identity and allows explicit export of the last valid contiguous prefix, including
its original/current copies of any retained profile. Restore into a new trusted
fresh store by separately initializing/importing; never silently recreate lost
history. Process races/interruption are tested; the platform-specific and
same-user tampering limitations above still apply, especially physical power loss.

The native Manager uses its fixed app identifier under the Windows OS-local data
root, explicitly opens or initializes the local store and makes mutations only
with the loaded store identity and expected revision. See [Manager](../../apps/manager/README.md)
for the actual local commands and UI scope. The next live Manager/runtime protocol
(P02.5) is separate; no ENB compatibility or game integration is implied.
