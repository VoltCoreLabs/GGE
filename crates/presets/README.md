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

This first version never unlinks or truncates anything (including stale/foreign staging files). One store has at most 128 revision names and 256 staging names, each bounded to 16 KiB plus a small envelope. Staging and committed names alias the same payload. Once full, it refuses rather than destroying history; compaction, app-level identity persistence, multiple-preset catalog, migration and damaged-store repair are future work. An interrupted initial creation may leave an unusable directory; it is not forcefully reinitialized. File ownership markers are identifiers, not authentication against a party with access to private application data.

The flush receipt is platform-specific: Linux syncs the file and containing directory and requires local hard links and usable procfs. Windows confirms a synced file and visible no-clobber link on a supported local filesystem, **not power-loss-safe directory metadata**. If metadata sync fails after publication, re-open and inspect; never resubmit blindly. Process termination tests exercise process interruption, not physical power loss.