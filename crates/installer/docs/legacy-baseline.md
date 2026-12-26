# H2: limited read-only Legacy baseline observation

This explicit development tool prepares part of the H2 evidence in ADR-0002.
It is **not** an approved GTA adapter, an installation preflight authorization,
an anti-cheat/session detector, or proof of a clean/vanilla game. It never
launches a process, loads a game executable, opens game memory, modifies files,
writes a receipt to disk, or has any network path. It observes one explicitly
selected local ordinary root only.

Windows x64, with the game closed (the existing bounded name-only process
snapshot is a conservative gate, not proof that no renamed process exists):

```powershell
cargo run --locked --release -p gge-installer --example legacy_baseline -- --root <EXACT_ABSOLUTE_SELECTED_FOLDER> --snapshot
cargo run --locked --release -p gge-installer --example legacy_baseline -- --root <EXACT_ABSOLUTE_SELECTED_FOLDER> --compare
```

The existing P03.1 accepted selected-root preflight supplies the four original
file rows, eleven foreign graphics marker rows, and the gge namespace. It
provides shape/build hints, not a verified commercial edition, storefront,
ownership or permission to write. An Enhanced name/unknown shape or a nonclear
process snapshot refuses optional content hashing. A present marker never
authorizes removing/adopting another mod or running two loaders. In particular,
existing ENB markers and bytes are observed/preserved; a root with these
markers is not proven vanilla. Separate clean-copy or reversible switching is
a distinct operation requiring explicit owner approval.

Only currently present ordinary selected files may be streamed for SHA-256,
with native exact-name/identity/ancestor handles and default-stream checks.
Maximum 64 MiB per file and 128 MiB attempted content per observation, charged
before reads even when hashing fails; no recursive walk, opening executable
code, or reading/archive extraction above the limit. The current two
archive-presence names may exceed these caps. They then produce a typed
incomplete observation, **not** an omitted row or full integrity seal. A
present foreign directory or gge namespace has only held directory-presence
evidence: contents are unknown and never enumerated by this tool. A missing
expected original, locked/reparse/alias/named-stream/unstable file or unknown
observation is incomplete. Native file handles are retained during each
observation and the exact preflight shape/build/name states are rechecked
before admitting evidence. This does not make absent names or whole directory
contents atomic and cannot defend against intentional concurrent changes.

Snapshot mode emits one JSON receipt; comparison mode emits the before
receipt, then waits for the exact explicit operator token `compare` followed
by Enter. It does nothing during the wait and never initiates the separately
authorized activity being compared. File pins drop between phases while the
exact root and ancestor pins and selected candidate remain in the same
process. Cancel with EOF, any other input or Ctrl+C. A second observation
compares the same root, shape/build and exact fixed catalogue; file identity
comparisons distinguish changed bytes and same-byte replacement, with typed
absent/new/missing/unknown outcomes. No imported receipt or hash from a
different process can claim same native root identity.

The fixed JSON fields contain technical shape/build, manual source (storefront
unverified), fixed names, typed states and limited byte lengths/SHA-256.
Native root/file identities, user paths, host/account data and file contents
remain private and are never serialized. No path is echoed in error strings.
A hash is a content fingerprint; users decide whether to retain or share the
stdout. No receipt is an authorization or authentication token.
Exit 0 means only a complete *limited* snapshot or comparison of the same
limited set; exit 2 means incomplete, changed, or changed scope and still
emits the typed receipt. Exit 1 is refusal/cancellation or an IO error.

The tool does not prove complete game integrity, a verified game build,
compatibility, vanilla, approved H1 route, Story Mode session, install
ownership or GPU inputs. All such authorization remains absent. H1/H2/H3 and
the actual game's separate evidence gates remain mandatory.
