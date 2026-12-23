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
