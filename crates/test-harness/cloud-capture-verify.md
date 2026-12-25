# Read-only verification of the original owned cloud capture

This independent Windows x64 example checks the **internal consistency** of
an already completed P06.1 owned native 1800-frame capture. It does not
render, access the game, generate fake images or video, change the existing
capture format, or report FPS. No files are created, replaced, deleted, moved
or written by the verifier.

Run with an explicit existing private capture directory and the **exact
trusted development shader bundle** used for that capture:

```powershell
cargo run --locked -p gge-test-harness --example cloud_capture_verify -- --capture 'C:\private\cloud-capture' --bundle 'C:\private\verified-temporal-dxbc'
```

The two named directories must have exact normalized long-name/case local
drive paths, not a namespace, network, alias, SUBST, reparse or redirected
path. Use a private offline capture that is no longer being written. The
bundle must contain the strict existing two-program manifest and both
actual DXBC files (the capture itself stores the manifest but not the
bytecode). The current capture schema is intentionally exact: run the
verifier before adding encoded video or other files to the capture
directory; unexpected extra files are refused. A filesystem unable to
report the required ordinary unnamed data-stream information is refused.

## Verified consistency

- Exact independently checked existing development DXBC layout, manifest
  bytes and both program hashes, matched to the copied capture manifest
  and metadata. No publisher signature or actual runtime process
  authentication is inferred from hashes.
- Exactly 3605 ordinary named default-stream files: 1800 raw RGBA32F files,
  1800 matching PNGs, `manifest.json`, `capture.csv`, `frames.csv`,
  `gpu-queries.csv` and last completion receipt `complete.txt`. Explicit
  bounds on each file and report, known names only, exact CSV header/key
  order, counts, metadata and receipt hashes.
- Exact scripted tick/frame/generation sequence, 30 Hz content timebase,
  60 seconds of sequence content, 256×144 extent, seed, weather interpolation,
  wind, camera and basis, quality steps (16/32/64), cut, history admission
  reason and two dispatches per frame against the original owned scene
  specification. Diagnostic reuse/shift counts must be bounded and absent
  when history was unavailable, with exact aggregate receipt counts.
- Each raw file's exact length and SHA256, finite bounded linear pixel
  values and exact original alpha from independently recomputed owned source
  rays. Recompute the numeric changed-pixel count and the expected opaque
  source-ray count; compare them to the reported values. Decode the actual
  bounded lossless PNG, require exact nonanimated RGBA8/sRGB format and
  source tick text, and compare every decoded byte to the prescribed raw
  Reinhard → IEC sRGB once, straight-alpha conversion. Refuse extra/trailing
  chunks, contradictory metadata, invalid CRC/decoding or mismatched pixels.
- Exact 3600 ordered query rows, two known passes for every admitted frame,
  driver declaration, valid raw start/end/frequency with exact calibrated
  nanosecond arithmetic; known unavailable/disjoint/skipped/timeout rows
  retain no fabricated numeric interval, native failure code must be a
  consistent negative HRESULT and permanent init/quarantine/timeout status
  cannot silently become a valid interval. Reject impossible current producer submission_Unavailable status, skips before eight earlier recorded intervals, and terminal abandoned/timeout counts exceeding the actual eight-slot ring. These are necessary bounds, not a reconstruction of exact retirement timing. Report valid/unavailable counts
  **only**, not FPS or a timing comparison.

The explicit native reader retains directory handles and verifies their
normalized DOS names, rejects reparse paths, extra/alias or hard-linked
files, and named/unknown alternate streams by native handle. Each file is
opened read-only with write/delete sharing denied, bounded, and exact
identity/length/path/default stream checked before and after each read.
The verified bundle's three handles remain pinned for the whole check.
Capture summary files and inventory are rechecked after all frames.
Only one raw+PNG pair is held at a time; the verifier reads the full
1,061,683,200 raw bytes plus actual PNGs and reports, rather than copying the
directory or loading the whole sequence into RAM.

This assumes an explicitly owned trusted private offline directory not
concurrently modified. It is not a transactional snapshot or authentication
against a malicious same-user process; the captured metadata and hashes have
no protected signing authority. It does not prove that the declared
software/physical adapter actually executed the capture, that history
diagnostics (whose per-pixel layer is not exported) are accurate beyond
their internally checked admissibility/count bounds, that a human has
reviewed visual quality, or that GPU pass intervals across unrelated clock
domains are comparable. Physical GPU, GTA V Legacy, measured FPS,
release quality and video acceptance are deliberately not claimed.

Portable tests exercise exact complete-sized report inventory and adversarial
metadata/hash/status/timing/raw/decoded-pixel handling with explicitly
synthetic **format-test-only** records and in-memory pixels. Authored native
Windows example tests check actual file handles/hardlinks/alternate-stream
refusals and the actual PNG decoder with a format-test image. No full-size
capture is manufactured for the tests. The verifier can be run on an actual
completed owned capture when one exists; the current code/cross-compile
does not claim that such a capture has been produced or verified.
