# Lossless preview of an existing owned cloud capture

The separate **opt-in** Windows x64 example packages the original PNGs of an
already completed P06.1 owned native cloud capture into a single video preview.
It does not render a frame, synthesize images, use an external encoder, resample
pixels, access GTA V, add music/audio, or infer measured FPS or GPU performance.
The original [read-only verifier](cloud-capture-verify.md) remains read-only.

Run only after the actual owned capture has finished and neither the capture
nor exact trusted development DXBC bundle is being modified:

```powershell
cargo run --locked -p gge-test-harness --example cloud_capture_preview -- --capture 'C:\private\cloud-capture' --bundle 'C:\private\verified-temporal-dxbc' --output-parent 'C:\private\previews' --name 'cloud-preview.avi'
```

All three directories must be pre-existing, explicitly owned/private, exact
normalized long-name/case local drive paths. The preview parent must be
outside the capture and bundle directories (a sibling or containing parent is
fine). Before creation, the actual pinned input root volume/file IDs are
compared with every retained output-parent ancestor ID, regardless of an
alternate DOS drive letter. The drive pins must name real physical volume roots
in native GUID form, not a mapped subdirectory that hides earlier ancestors.
The chosen leaf is a new lowercase ASCII name (1–64 letters, digits, dash or
underscore before `.avi`; no reserved Windows device names). No
directory is created; a previously existing name, hard link, symlink/reparse,
alternate stream, alias, or other collision cannot be opened for replacement.
The shared read-only reader pins the complete path and validates actual native
ordinary file identity, volume, exact path/length and unnamed default stream.
The new file uses atomic create-new and an exclusive native handle, then
validates that handle before writing and after independent readback.

## Exact provenance and format

- First run the complete original capture verifier: exact trusted two-program
  bundle and manifest, 3605-file capture inventory, metadata and receipt,
  1800 ordered raw+PNG pairs, exact raw alpha/pixels and decoded RGBA8
  conversion, scripted scene/clock/quality/history/dispatch metadata, and all
  3600 query rows. Retain the pinned roots, trusted bundle file handles,
  original summary bytes, and exact verified per-frame hashes. Until this
  succeeds and the complete 1800-frame size plan is known, **no output file is
  created**.
- A single AVI 1.0 video stream (`vids`, `MPNG`) holds one original PNG file
  verbatim in every `00dc` packet, in tick order 0–1799. The original decoded
  RGBA pixels and PNG metadata (including alpha and source ticks) are preserved
  byte-for-byte; there is no RGB/YUV transfer, lossy compression or new codec.
  Each packet is a keyframe; the `idx1` table points to the exact packet headers.
  The stream rational is scale 1, rate 30, length 1800, i.e. **60 seconds of
  scripted content**, not a rendering-time or measured FPS statement.
- Exactly 256×144, 1800 frames and 30/1 timebase. No audio or other streams,
  RIFF/OpenDML extensions or arbitrary metadata/extra chunks. Per-packet bound
  is the original 512 KiB and explicit AVI file cap is 1 GiB; even the worst
  admitted packet inventory has only 943,761,832 output bytes with headers,
  padding and index. No whole sequence is buffered in RAM.
- The writer rereads each original PNG through the pinned reader and checks its
  SHA256 against the already verified capture row before copying it. After
  writing the immutable packet/index order and flushing, an independent
  bounded reader scans the actual RIFF/list/header fields, exact rational and
  dimensions, each actual packet, zero padding, actual observed offsets and
  ordered keyframe index, exact file size and EOF. It invokes the original
  strict PNG decoder on every actual packet and repeats the original
  per-frame raw/hash/pixel comparison using the verified capture row.
  Final capture summary/inventory and the exclusive new file's exact identity,
  length, default stream and write time are rechecked before printing success.

Failure before creation leaves no preview file. Failure after creation may
leave only a new **unaccepted** partial/failed leaf, with no success receipt;
the example never deletes, overwrites, renames or retries a file. Choose a new
name after investigating such a failure. The original capture/bundle are
read-only and unchanged. This assumes private offline input and output, not
security against intentional concurrent rewriting or DOS drive remapping by
another same-user process, or authentication of the claimed graphics
adapter/process.

The frame-packet layout follows the [Microsoft AVI RIFF reference](https://learn.microsoft.com/windows/win32/directshow/avi-riff-file-reference).
`MPNG` is the [PNG video codec tag in FFmpeg's RIFF mapping](https://ffmpeg.org/doxygen/trunk/riff_8c_source.html);
it preserves the exact original PNG including its fourth channel, unlike
32-bit BI_RGB DIB's generally unused high byte. Players need support for PNG
video in AVI; universal Windows player compatibility is not claimed.

Portable format tests use three explicit tiny **synthetic 2×2 format-only**
PNG packets (not a cloud capture), inspect exact RIFF/index/timing/padding,
reject malformed/truncated/reordered/extra packets and bounds, and exercise a
small-packet in-memory 1800-entry index and the exact worst-case size plan.
The native Windows fixture authors only a private tiny test file, verifies
actual exclusive handle identity/readback and PNG decoder pixels, and
proves no-clobber / hard-link / named-stream / path-escape refusals. No
full-size native capture or preview is manufactured by these tests. Real
60-second owned capture, visual quality review, hardware performance,
game integration and authenticated execution remain separate evidence gates.
