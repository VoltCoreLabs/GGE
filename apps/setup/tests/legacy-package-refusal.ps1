# Native hosted Windows-only build refusal witness; never installs or launches Setup.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if (!$IsWindows -or $env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted') {
    throw 'This fixture is restricted to the explicitly hosted Windows CI runner.'
}
$root = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '../../..')).FullName
$manager = Join-Path $root 'target/x86_64-pc-windows-msvc/release/gge-manager.exe'
$managerOnly = Join-Path $root 'target/x86_64-pc-windows-msvc/release/Setup.exe'
$legacyParent = Join-Path $root 'target/legacy-release'
if (Test-Path -LiteralPath $legacyParent) { throw 'Refusal fixture requires a fresh Legacy attempt namespace.' }
$managerBefore = (Get-FileHash -LiteralPath $manager -Algorithm SHA256).Hash
$setupBefore = (Get-FileHash -LiteralPath $managerOnly -Algorithm SHA256).Hash
$managerEvidencePath = Join-Path (Split-Path -Parent $manager) "gge-manager.$($managerBefore.ToLowerInvariant()).gpui-build.json"
$managerEvidenceBefore = (Get-FileHash -LiteralPath $managerEvidencePath -Algorithm SHA256).Hash
# The already built workspace target is canonical on the hosted runner, unlike
# some shorthand TEMP paths. The actual native verifier still proves its root.
$sandbox = Join-Path (Join-Path $root 'target') ('gge-p033-refusal-' + [Guid]::NewGuid().ToString('N'))
if (Test-Path -LiteralPath $sandbox) { throw 'Fixture sandbox collision.' }
[IO.Directory]::CreateDirectory($sandbox) | Out-Null
$buildTemp = Join-Path (Join-Path $root 'target') ('gge-p033-temp-' + [Guid]::NewGuid().ToString('N'))
if (Test-Path -LiteralPath $buildTemp) { throw 'Fixture temporary-directory collision.' }
[IO.Directory]::CreateDirectory($buildTemp) | Out-Null
$previousTemp = @{}
foreach ($key in @('TEMP','TMP','TMPDIR')) {
    $previousTemp[$key] = [Environment]::GetEnvironmentVariable($key,'Process')
    [Environment]::SetEnvironmentVariable($key,$buildTemp,'Process')
}
try {
    [IO.Directory]::CreateDirectory((Join-Path $sandbox 'gge')) | Out-Null
    $raw = '{"schema_version":1,"kind":"gge.legacy.release","key_id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","release_version":"1.2.3","assets":[{"path":"gge/a.bin","bytes":0,"sha256":"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"}]}'
    $manifest = Join-Path $sandbox 'release-manifest.json'
    [IO.File]::WriteAllText($manifest,$raw,[Text.UTF8Encoding]::new($false))
    [IO.File]::WriteAllBytes((Join-Path $sandbox 'release-manifest.sig'),[byte[]]::new(64))
    [IO.File]::WriteAllBytes((Join-Path $sandbox 'gge/a.bin'),[byte[]]::new(0))
    $digest = (Get-FileHash -LiteralPath $manifest -Algorithm SHA256).Hash.ToLowerInvariant()
    $snapshot = @(Get-ChildItem -LiteralPath $sandbox -Recurse -File | Sort-Object FullName | ForEach-Object {
        "$($_.FullName.Substring($sandbox.Length))|$($_.Length)|$((Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash)"
    })
    # Move only our exact fixture to the writable Legacy target ancestor. The
    # script must refuse before Cargo/attempt mkdir and preserve all bytes.
    [IO.Directory]::Move($sandbox,$legacyParent)
    try {
        $overlapRefused = $false
        try {
            & (Join-Path $root 'scripts/build-manager-setup.ps1') -ManagerAlreadyBuilt `
                -LegacyReleaseRoot $legacyParent -LegacyReleaseVersion '1.2.3' -LegacyManifestSha256 $digest
        } catch {
            if ($_.ToString() -cnotmatch 'Signed release source overlaps the writable Legacy build target') { throw }
            $overlapRefused = $true
        }
        if (!$overlapRefused) { throw 'Overlap must refuse before build.' }
        $overlapAfter = @(Get-ChildItem -LiteralPath $legacyParent -Recurse -File | Sort-Object FullName | ForEach-Object {
            "$($_.FullName.Substring($legacyParent.Length))|$($_.Length)|$((Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash)"
        })
        if (Compare-Object -ReferenceObject $snapshot -DifferenceObject $overlapAfter) { throw 'Overlapping release source bytes changed.' }
        if (@(Get-ChildItem -LiteralPath $legacyParent).Count -ne 3 -or @(Get-ChildItem -LiteralPath (Join-Path $legacyParent 'gge')).Count -ne 1) {
            throw 'Unexpected overlap source directory changes.'
        }
        Write-Output 'PASS overlap refusal before Cargo: exact source inventory unchanged.'
    } finally {
        [IO.Directory]::Move($legacyParent,$sandbox)
    }
    # Actual substituted drive alias to this exact private source. Pick a
    # currently unused letter, never replace an existing mapping; remove only
    # our completed creation in finally, on the explicitly hosted runner.
    $used = @([IO.DriveInfo]::GetDrives() | ForEach-Object { $_.Name.Substring(0,1).ToUpperInvariant() })
    $letter = @('Z','Y','X','W','V','U','T') | Where-Object { $_ -cnotin $used } | Select-Object -First 1
    if (!$letter) { throw 'No unused fixture drive letter.' }
    $substExe = Join-Path ([Environment]::GetFolderPath('System')) 'subst.exe'
    $alias = "$($letter):"
    & $substExe $alias $sandbox
    if ($LASTEXITCODE -ne 0) { throw 'Unable to create the owned substituted drive fixture.' }
    try {
        $substRefused = $false
        try {
            & (Join-Path $root 'scripts/build-manager-setup.ps1') -ManagerAlreadyBuilt `
                -LegacyReleaseRoot ($alias+'\') -LegacyReleaseVersion '1.2.3' -LegacyManifestSha256 $digest
        } catch {
            if ($_.ToString() -cnotmatch 'Substituted drive paths are not eligible') { throw }
            $substRefused = $true
        }
        if (!$substRefused -or (Test-Path -LiteralPath $legacyParent)) { throw 'Substituted drive must refuse before build.' }
        $substAfter = @(Get-ChildItem -LiteralPath $sandbox -Recurse -File | Sort-Object FullName | ForEach-Object {
            "$($_.FullName.Substring($sandbox.Length))|$($_.Length)|$((Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash)"
        })
        if (Compare-Object -ReferenceObject $snapshot -DifferenceObject $substAfter) { throw 'Substituted source bytes changed.' }
        if (@(Get-ChildItem -LiteralPath $sandbox).Count -ne 3 -or @(Get-ChildItem -LiteralPath (Join-Path $sandbox 'gge')).Count -ne 1) {
            throw 'Unexpected substituted source directory changes.'
        }
        Write-Output 'PASS actual substituted-drive refusal before Cargo: exact source inventory unchanged.'
    } finally {
        & $substExe $alias '/D'
        if ($LASTEXITCODE -ne 0) { throw 'Unable to remove the owned fixture drive mapping.' }
    }
    # Effective temp paths are another actual write destination. Force the
    # source itself to be TEMP/TMP, and demand a read-only pre-Cargo refusal.
    foreach ($key in @('TEMP','TMP','TMPDIR')) { [Environment]::SetEnvironmentVariable($key,$sandbox,'Process') }
    try {
        $tempRefused = $false
        try {
            & (Join-Path $root 'scripts/build-manager-setup.ps1') -ManagerAlreadyBuilt `
                -LegacyReleaseRoot $sandbox -LegacyReleaseVersion '1.2.3' -LegacyManifestSha256 $digest
        } catch {
            if ($_.ToString() -cnotmatch 'Signed release source overlaps a writable temporary directory') { throw }
            $tempRefused = $true
        }
        if (!$tempRefused -or (Test-Path -LiteralPath $legacyParent)) { throw 'Temporary overlap must refuse before build.' }
        $tempAfter = @(Get-ChildItem -LiteralPath $sandbox -Recurse -File | Sort-Object FullName | ForEach-Object {
            "$($_.FullName.Substring($sandbox.Length))|$($_.Length)|$((Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash)"
        })
        if (Compare-Object -ReferenceObject $snapshot -DifferenceObject $tempAfter) { throw 'Temporary overlap source bytes changed.' }
        if (@(Get-ChildItem -LiteralPath $sandbox).Count -ne 3 -or @(Get-ChildItem -LiteralPath (Join-Path $sandbox 'gge')).Count -ne 1) {
            throw 'Unexpected temporary overlap source directory changes.'
        }
        Write-Output 'PASS temporary overlap refusal before Cargo: exact source inventory unchanged.'
    } finally {
        foreach ($key in @('TEMP','TMP','TMPDIR')) { [Environment]::SetEnvironmentVariable($key,$buildTemp,'Process') }
    }
    $receipt = [Collections.Generic.List[string]]::new()
    $refused = $false
    try {
        & (Join-Path $root 'scripts/build-manager-setup.ps1') -ManagerAlreadyBuilt `
            -LegacyReleaseRoot $sandbox -LegacyReleaseVersion '1.2.3' -LegacyManifestSha256 $digest 2>&1 |
            ForEach-Object { $receipt.Add($_.ToString()); Write-Output $_ }
    } catch {
        $refused = $true
        $receipt.Add($_.ToString())
    }
    if (!$refused -or (($receipt -join "`n") -cnotmatch 'NoTrustedKey')) {
        throw 'Expected actual compiled production trust refusal, not an unrelated build error or a fake success.'
    }
    $attempts = @(Get-ChildItem -LiteralPath $legacyParent)
    if ($attempts.Count -ne 1 -or !$attempts[0].PSIsContainer -or
        $attempts[0].Name -cnotmatch '^attempt-[0-9a-f]{32}$' -or
        ($attempts[0].Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
        throw 'Expected exactly one freshly owned Legacy build attempt.'
    }
    $legacy = Join-Path $attempts[0].FullName 'x86_64-pc-windows-msvc/release'
    foreach ($name in @('Setup.exe','gge-setup.exe')) {
        if (Test-Path -LiteralPath (Join-Path $legacy $name)) { throw 'Legacy refusal published an executable.' }
    }
    if ((Get-FileHash -LiteralPath $manager -Algorithm SHA256).Hash -cne $managerBefore -or
        (Get-FileHash -LiteralPath $managerOnly -Algorithm SHA256).Hash -cne $setupBefore -or
        (Get-FileHash -LiteralPath $managerEvidencePath -Algorithm SHA256).Hash -cne $managerEvidenceBefore) { throw 'Manager-only artifact or exact renderer event receipt changed.' }
    $after = @(Get-ChildItem -LiteralPath $sandbox -Recurse -File | Sort-Object FullName | ForEach-Object {
        "$($_.FullName.Substring($sandbox.Length))|$($_.Length)|$((Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash)"
    })
    if (Compare-Object -ReferenceObject $snapshot -DifferenceObject $after) { throw 'Release source fixture changed.' }
    Write-Output 'PASS actual Legacy packaging refuses unknown production trust; no release executable, pristine Manager-only artifacts and source.'
 } finally {
    foreach ($key in @('TEMP','TMP','TMPDIR')) { [Environment]::SetEnvironmentVariable($key,$previousTemp[$key],'Process') }
    # Preserve unexpected or incomplete temp output instead of erasing it.
    if (@(Get-ChildItem -LiteralPath $buildTemp).Count -eq 0) { [IO.Directory]::Delete($buildTemp,$false) }
    # Unique fixture-only folder and known contents, never remove workspace output.
    [IO.File]::Delete((Join-Path $sandbox 'gge/a.bin'))
    [IO.File]::Delete((Join-Path $sandbox 'release-manifest.sig'))
    [IO.File]::Delete((Join-Path $sandbox 'release-manifest.json'))
    if (Test-Path -LiteralPath (Join-Path $sandbox 'gge')) { [IO.Directory]::Delete((Join-Path $sandbox 'gge'),$false) }
    [IO.Directory]::Delete($sandbox,$false)
}

# The intentionally failed native Cargo process leaves LASTEXITCODE nonzero.
# Only this fully proven refusal fixture may report success, after all guards
# and the finally cleanup complete normally. Do not mask an exception.
exit 0
