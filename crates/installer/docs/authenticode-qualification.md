# P07.3: read-only native Authenticode observation (provisional)

Public signing/commercial trust is **BLOCKED**: no reviewed publisher certificate
fingerprint or private signing key is present. The production publisher SHA-256
list is intentionally empty and cannot be supplied by a caller. The product
does not sign, install or modify certificates, release files or game data, execute
an artifact, retrieve network URLs, or bypass a Windows trust result.
The separate Ed25519 signed Legacy package format and its empty release key
catalogue are unchanged. Neither check supplies the other one's authority.

The caller supplies an explicitly selected existing NativeRoot and a fixed
artifact role: gge-manager.exe or Setup.exe. Expected size, full-file SHA-256,
and four-part version are comparison inputs, not trust. The exact local regular
x64 PE file/parent/ancestors are pinned, without write/delete sharing on the file;
existing checks refuse aliases, reparse points, ADS, hard links and locks.
OriginalFilename and ProductName must match the fixed role. Rehash and inspect
the same selected handle with full identity/metadata/stream checks before and
after the synchronous native call. A drift invalidates its status as artifact
evidence; no file changes.

The private FFI obtains a bounded OS-reported absolute system directory, appends
the fixed wintrust.dll filename, and loads with SYSTEM32 dependency search. It
checks the actual loaded module full path by Windows ordinal case-insensitive
comparison before resolving any export, refusing already-loaded basename aliases. It passes both the held read handle and exact selected path,
uses the Generic Verify V2 policy, WTD_UI_NONE with no parent HWND, cache-only
URL retrieval, chain revocation checking (excluding the root), MD2/MD4 disabled,
and exact primary signature/secondary count. It does not retry with weaker
revocation or policy. Every VERIFY is paired with an explicit CLOSE, including
a nonzero provider result; RAII closes on earlier unwinding. Native LONG values
are retained exactly: only zero is an OS cached-trust observation, not an
HRESULT success test. Offline chain/revocation unavailable, no signature
observed, provider refusal, unavailable identity and failed CLOSE are separate.
Only a unique primary signer with a known zero secondary count and successful
status can expose its DER certificate SHA-256 from the live provider state;
missing/ambiguous state is unavailable. Even zero plus a signer fingerprint
does not authorize release: the reviewed publisher list remains empty.

Primary API contracts:
- [GetSystemDirectoryW](https://learn.microsoft.com/en-us/windows/win32/api/sysinfoapi/nf-sysinfoapi-getsystemdirectoryw)
- [LoadLibraryExW](https://learn.microsoft.com/en-us/windows/win32/api/libloaderapi/nf-libloaderapi-loadlibraryexw)
- [GetModuleFileNameW](https://learn.microsoft.com/en-us/windows/win32/api/libloaderapi/nf-libloaderapi-getmodulefilenamew)
- [WinVerifyTrust](https://learn.microsoft.com/en-us/windows/win32/api/wintrust/nf-wintrust-winverifytrust)
- [WINTRUST_FILE_INFO](https://learn.microsoft.com/en-us/windows/win32/api/wintrust/ns-wintrust-wintrust_file_info)
- [WINTRUST_DATA](https://learn.microsoft.com/en-us/windows/win32/api/wintrust/ns-wintrust-wintrust_data)
- [WINTRUST_SIGNATURE_SETTINGS](https://learn.microsoft.com/en-us/windows/win32/api/wintrust/ns-wintrust-wintrust_signature_settings)
- [Microsoft multiple-signature example](https://learn.microsoft.com/en-us/samples/microsoft/windows-classic-samples/winverifytrust-signiture-verification/)
- [Provider-state helper](https://learn.microsoft.com/en-us/windows/win32/api/wintrust/nf-wintrust-wthelperprovdatafromstatedata)
- [Signer-chain helper](https://learn.microsoft.com/en-us/windows/win32/api/wintrust/nf-wintrust-wthelpergetprovsignerfromchain)

Native tests invoke the real provider against two exact temporary unsigned
data-only PE resource fixtures (not built release binaries/game files), inspect
actual VERIFY/CLOSE raw statuses, and check no source changes. Wrong version,
foreign product, malformed certificate table, missing role, actual file lock,
hard link and ADS refusal preserve fixture bytes. The status/allowlist negative
tests are synthetic policy witnesses, not signed artifact evidence. The
ordinary Windows tests must actually run; cross-target builds alone are not
evidence of signature verification. Real signed Setup.exe/Manager, recognized
publisher certificate, potentially stale/offline revocation decisions, clean
consumer Windows, actual signed package/install, and P07.3 release sign-off
remain distinct unresolved checks. This is not a guard against a hostile OS,
provider replacement or arbitrary privileged concurrent remount.
