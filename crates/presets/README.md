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
- Effect parameters are not yet part of this vertical slice. Inputs containing unsupported settings are rejected, never silently dropped. Migrations, durable store/backup/recovery, per-effect capability validation and runtime revision/ACK remain separate acceptance items. Enhanced is not a supported target.

## P02.4b: local store for the active preset (Windows / Linux)

The caller owns a local, access-controlled application-data parent. It supplies **no preset filenames**. Create a fresh fixed child, retain its generated identity with the app, and pass that identity on reopen. A foreign/existing directory is never taken over. Parent components must be real directories, not symlinks/junctions. Parent renaming is pinned by directory handles on Windows; Linux traverses relative to pinned directory descriptors. Windows accepts only absolute local drive paths. Do not treat local same-user tampering or an untrusted/network filesystem as a supported deployment.

A validated preset is sealed together with store ID and revision. A writer reserves a same-directory staging slot with exclusive creation, writes/syncs/closes, reopens and compares the bytes and decoded preset, then publishes an **immutable** revision with one no-clobber hard link. Two processes with the same expected revision cannot both win. Publication changes the *logical current version*: no mutable JSON filename is replaced. Reads choose a contiguous validated history or report corruption; a previous good revision can be requested explicitly. No live engine state is implied.

This first version never unlinks or truncates anything (including stale/foreign staging files). One store has at most 128 revision names and 256 staging names, each bounded to 16 KiB plus a small envelope. Staging and committed names alias the same payload. Once full, it refuses rather than destroying history; compaction, Manager integration of the managed identity receipt described below, multiple-preset catalog, migration and damaged-store repair are future work. An interrupted initial creation may leave an unusable directory; it is not forcefully reinitialized. File ownership markers are identifiers, not authentication against a party with access to private application data.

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
This slice does not implement schema migration, user-facing
repair/rollback, compaction, manager UI or runtime application of presets.
