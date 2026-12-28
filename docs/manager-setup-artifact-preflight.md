# Manager-only Setup developer artifact — gated preflight (P03.3)

This is a distribution **preflight**, not a release, license approval, signing
route, installer invocation or upload. GGE currently builds the unsigned
single-file native Manager-only Setup in hosted Windows CI and verifies actual
owned install, repair, installed Manager smoke and uninstall. Those checks do
not establish clean consumer Windows compatibility, public distribution
permission, game installation, GTA/ENB compatibility or a valid signature.

## Phase 1: read-only notice inventory

`scripts/check-manager-setup-notices.ps1` is standalone and is not wired into
the workflow by this change. Its only intended execution is after the already
provisioned exact Windows x64 hosted build, with the actual checked-out commit
and existing pinned Rust 1.100.1 toolchain/registry. This assumes a trusted,
non-concurrent disposable host and checks the full tracked tree against HEAD
before and after inventory. Offline Cargo metadata may manage its existing
local cache; there are no intentional workspace/payload writes or network
requests. It uses absolute existing
compiler/Cargo executables, not a rustup install or Cargo fetch. Metadata is
locked and offline, filtered to `x86_64-pc-windows-msvc`, with two member
manifests: Manager default and Setup `bundle-manager` (which requires
`native-ui`, not `bundle-legacy-release`). It verifies the selected roots and
feature flags; traverses only normal/build edges, including procedural macros
and same-platform host build dependencies, not dev edges; deduplicates full
resolved package IDs internally and checks name/version/source/checksum
against the exact bounded Cargo.lock. Registry checksum is the **expected lock
checksum**, not a new verification of unpacked executable/source bytes.
Metadata describes a resolved graph, not the compiler's exact linked unit
graph; resolver feature unification across dependency kinds can conservatively
include dependencies. The inventory is not a binary SBOM or a license verdict.

Actual source inventory at `7a59d6ba`: Cargo.lock has 352 packages; a
read-only conservative all-edge lock walk (including dev and other-platform
edges) reaches 346 from Manager, 344 from Setup, 347 union (six workspace and
341 crates.io packages). The GPUI lock closure alone reaches 312. The old
harness notice collector's 256 bound is not transferable. The new script caps
against the audited lock total (352); any growth needs separate review. The
actual selected Windows graph and actual license files have not yet been
observed. The source-only cloud has no installed Cargo compiler or unpacked
registry cache. Do not fetch crates solely to guess this inventory.

Only ordinary fixed-drive paths in the exact checked workspace or existing
crates.io registry source namespace qualify, with directory ancestry/reparse
checks and exact package manifest names. The six known workspace packages
use the exact top-level MIT notice; unexpected local packages or license
declarations block. Registry package names, versions and source are matched
to the lock. The package manifest and root conventional notice files or
explicit package-declared confined relative license-file are read/hash bounded
with strict UTF-8 notice text checks. Nonstandard declared files, file-only
licenses, complex/legacy expressions, missing/refused files, unreviewed
bundled data/native/graphics asset obligations and unexpected sources remain
review issues. Conventional filenames are not proof that all obligations are
met. No traversal of arbitrary license paths, no recursive collection of
package source, no copying or distributing license payloads in PR.

The standalone command is intentionally fail-closed:

```powershell
./scripts/check-manager-setup-notices.ps1
```

It emits an exact source/lock/target header, bounded package rows with safe
logical package identities, lock checksums, actual manifest and relative
notice names/bytes/SHA-256 (no raw ID paths, native logs, notice contents or
private metadata), per-root features, closed issue codes and inventory digest.
It always exits nonzero and sets `artifact_eligible=false` even if all
conventional notices are present: the exact inventory and actual obligations
must be independently reviewed. A later mandatory validation would compare
the exact reviewed closure and approved obligations, not turn this inventory
exit into an unconditional success. Missing, unsupported or unknown
obligations must block upload. The current workflow remains unchanged.

Cargo references: [metadata](https://doc.rust-lang.org/cargo/commands/cargo-metadata.html),
[dependency kinds/features](https://doc.rust-lang.org/cargo/reference/features.html),
[manifest license fields](https://doc.rust-lang.org/cargo/reference/manifest.html#the-license-and-license-file-fields).

## Phase 2: bind the actual tested executable (design only)

Once the notice inventory and exact topology are reviewed, preserve the
existing native build/checksum and test assertions. Enrich the existing
Manager-only build/checksum step's **private runner evidence** before the
native installer tests, not by rebuilding later:

- Exact checkout SHA, package version matched from Manager and Setup,
  selected Manager-only flavor, Windows x64, actual release Manager exact
  size/SHA-256 and actual Setup.exe size/SHA-256, native gge-setup.exe alias
  matching bytes and size. Bind actual Manager evidence and exact asInvoker,
  uiAccess=false, PE32+ x64 identity already verified by the build script.
- Native install/repair reaches the Manager currently embedded in that
  Setup, and independently verifies installed Manager SHA-256 against the
  existing tested release bytes; installed-manager native UIA and actual
  uninstall/user-data preservation must both settle successful. Bind their
  existing exact executable identity receipts/step success, not scraped
  arbitrary logs or a new invoke. Authenticode observation must remain
  unsigned as actually tested; do not treat hashes as publisher signature.
- After all ordinary gates including uninstall and the reviewed notice
  validation, requalify the exact same original Manager+Setup+alias files
  and hashes/size/product/version/checkout. Refuse any source difference.
  No rebuild, install, execution, signing, download or stale fallback.

A separate main-push-success prepare/upload could then stage only the
verified tested Setup.exe and fixed RU/EN README/HASH/approved notices,
with the embedded Manager hash stated as provenance (not a separately
included executable). Exact closed ordinary-file inventory, check staged
and source hashes, no SDK, PDB, logs, user data or paths. Label the unsigned,
current-user, Manager-only developer artifact, not a GTA runtime or public
release; do not bypass OS protections. No PR upload or GitHub Release,
no force/overwrite, short-lived artifact. Preserve the existing owned cloud
preview/hardware gates and their artifact independently; integrate workflow
changes only on the exact accepted topology with all required evidence.
