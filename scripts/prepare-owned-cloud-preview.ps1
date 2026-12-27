# Windows CI only. Package the existing release executable, never build/run it here.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -cne 'true' -or $env:GITHUB_EVENT_NAME -cne 'push' -or $env:GITHUB_REF -cne 'refs/heads/main' -or $env:RUNNER_OS -cne 'Windows') {
    throw 'Owned preview packaging is restricted to successful Windows main-push CI.'
}

function Get-PlainFile([string]$Path) {
    $file = Get-Item -LiteralPath $Path -Force
    if ($file.PSIsContainer -or $file.Length -le 0 -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
        throw 'Owned preview requires a nonempty ordinary file.'
    }
    [void](Get-PlainDirectory $file.Directory.FullName)
    return $file
}
function Get-PlainDirectory([string]$Path) {
    $dir = Get-Item -LiteralPath $Path -Force
    if (!$dir.PSIsContainer -or ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
        throw 'Owned preview requires an ordinary directory.'
    }
    # Verify the full lexical ancestry before allowing a release/source,
    # registry, stage or other directory to authorize file reads or writes.
    for ($ancestor = $dir.Parent; $null -ne $ancestor; $ancestor = $ancestor.Parent) {
        if (($ancestor.Attributes -band [IO.FileAttributes]::Directory) -eq 0 -or ($ancestor.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw 'Owned preview directory ancestry contains a reparse point or non-directory.'
        }
    }
    return $dir
}
function Get-Sha([string]$Path) {
    return (Get-FileHash -LiteralPath (Get-PlainFile $Path).FullName -Algorithm SHA256).Hash.ToLowerInvariant()
}
function Assert-ExactNames([string]$Path, [string[]]$Names) {
    [void](Get-PlainDirectory $Path)
    $children = @(Get-ChildItem -LiteralPath $Path -Force)
    if ($children.Count -ne $Names.Count) { throw 'Unexpected owned preview inventory count.' }
    foreach ($name in $Names) {
        if (@($children | Where-Object Name -CEQ $name).Count -ne 1) {
            throw 'Unexpected owned preview inventory name.'
        }
    }
}

# Only exact locked package metadata and conventional public license/notice
# text files enter the README. Never serialize cargo metadata or source paths.
function Read-BoundedNotice([System.IO.FileInfo]$File) {
    $stream = [IO.File]::Open($File.FullName, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    try {
        if ($stream.Length -le 0 -or $stream.Length -gt 131072) { throw 'Dependency notice size refused.' }
        $bytes = [byte[]]::new([int]$stream.Length)
        $stream.ReadExactly($bytes, 0, $bytes.Length)
        if ($stream.ReadByte() -ne -1) { throw 'Dependency notice grew while reading.' }
    } finally { $stream.Dispose() }
    $text = [Text.UTF8Encoding]::new($false, $true).GetString($bytes)
    if ($text -match '[\x00-\x08\x0B\x0C\x0E-\x1F\x7F]') { throw 'Dependency notice is not ordinary text.' }
    return $text
}
function Get-LockedNotices {
    $json = & cargo metadata --offline --locked --format-version 1 --filter-platform x86_64-pc-windows-msvc
    if ($LASTEXITCODE -ne 0) { throw 'Locked Windows dependency metadata failed.' }
    $metadata = ConvertFrom-Json -InputObject ($json -join "`n") -Depth 100
    $repo = (Get-PlainDirectory '.').FullName.TrimEnd([IO.Path]::DirectorySeparatorChar)
    $expectedRoot = Join-Path $repo 'crates/test-harness/Cargo.toml'
    $roots = @($metadata.packages | Where-Object { $_.name -ceq 'gge-test-harness' -and !$_.source -and [IO.Path]::GetFullPath($_.manifest_path) -ieq [IO.Path]::GetFullPath($expectedRoot) })
    if ($roots.Count -ne 1 -or !$metadata.resolve) { throw 'Expected exact harness dependency root.' }

    $nodes = [System.Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    $packages = [System.Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    foreach ($node in $metadata.resolve.nodes) { $nodes.Add($node.id, $node) }
    foreach ($package in $metadata.packages) { $packages.Add($package.id, $package) }
    $seen = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $pending = [System.Collections.Generic.Queue[string]]::new()
    $pending.Enqueue($roots[0].id)
    while ($pending.Count -gt 0) {
        $id = $pending.Dequeue()
        if (!$seen.Add($id)) { continue }
        if ($seen.Count -gt 256 -or !$nodes.ContainsKey($id) -or !$packages.ContainsKey($id)) {
            throw 'Unexpected locked dependency closure.'
        }
        foreach ($dep in $nodes[$id].deps) {
            if (@($dep.dep_kinds | Where-Object { $null -eq $_.kind -or $_.kind -ceq 'build' }).Count -gt 0) {
                $pending.Enqueue($dep.pkg)
            }
        }
    }

    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path ([Environment]::GetFolderPath('UserProfile')) '.cargo' }
    $cargoRoot = Get-PlainDirectory $cargoHome
    $registry = Get-PlainDirectory (Join-Path $cargoRoot.FullName 'registry')
    $registrySrc = Get-PlainDirectory (Join-Path $registry.FullName 'src')
    $registryRoot = $registrySrc.FullName.TrimEnd([IO.Path]::DirectorySeparatorChar)
    $namePattern = '^(?:LICENSE|NOTICE|COPYING)(?:[-_.][A-Za-z0-9._-]{1,48})?$'
    $result = [Text.StringBuilder]::new()
    [void]$result.Append("`n## Locked dependency notices`n`nThese are the available conventional notice texts from the locked Windows-target harness dependency closure (normal/build). No public-release license sufficiency is asserted.`n")
    $selected = @($seen | ForEach-Object { $packages[$_] } | Sort-Object -Property name,version,id -CaseSensitive)
    foreach ($package in $selected) {
        if ($package.name -cnotmatch '^[A-Za-z0-9_-]{1,80}$' -or $package.version -cnotmatch '^[A-Za-z0-9.+-]{1,80}$') {
            throw 'Unexpected dependency name or version.'
        }
        $manifest = [IO.Path]::GetFullPath($package.manifest_path)
        $directory = [IO.Path]::GetDirectoryName($manifest)
        if ([IO.Path]::GetFileName($manifest) -cne 'Cargo.toml') { throw 'Unexpected dependency manifest name.' }

        if ($null -eq $package.source) {
            # Local first-party packages must be under this exact checkout;
            # only the root GGE MIT notice is used for them.
            if (!$directory.StartsWith($repo + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase) -and $directory -ine $repo) {
                throw 'External path dependency refused.'
            }
            $at = Get-PlainDirectory $directory
            while ($at.FullName -ine $repo) { $at = Get-PlainDirectory $at.Parent.FullName }
            [void](Get-PlainFile $manifest)
            if ($package.license -cne 'MIT' -or $package.license_file) { throw 'Unexpected local package license.' }
            continue
        }
        # Cargo's exact crates.io source, not a local replacement, Git checkout,
        # arbitrary manifest location, registry cache archive or other project.
        if ($package.source -cne 'registry+https://github.com/rust-lang/crates.io-index') { throw 'Unreviewed dependency source refused.' }
        $indexPath = [IO.Path]::GetDirectoryName($directory)
        if ([IO.Path]::GetDirectoryName($indexPath) -ine $registryRoot -or [IO.Path]::GetFileName($directory) -cne "$($package.name)-$($package.version)" -or [IO.Path]::GetFileName($indexPath) -cnotmatch '^(?:index\.crates\.io|github\.com)-[0-9a-f]{16}$') {
            throw 'Dependency manifest is outside the exact Cargo registry source root.'
        }
        [void](Get-PlainDirectory $indexPath)
        $dir = Get-PlainDirectory $directory
        [void](Get-PlainFile $manifest)
        if ($package.license -and ($package.license -cnotmatch '^[A-Za-z0-9 .()+/\-]{1,256}$')) { throw 'Unexpected package license identifier.' }
        $notices = @(Get-ChildItem -LiteralPath $dir.FullName -Force | Where-Object { $_.Name -match $namePattern } | Sort-Object Name -CaseSensitive)
        if ($notices.Count -eq 0 -or $notices.Count -gt 16) { throw "Missing or ambiguous reviewed notice for $($package.name) $($package.version)." }
        if ($package.license_file) {
            # A package-declared license file must be a selected conventional
            # root-level name; no traversal or unreviewed alternate path.
            if ($package.license_file -notmatch $namePattern -or @($notices | Where-Object Name -CEQ $package.license_file).Count -ne 1) {
                throw "Unsupported declared license file for $($package.name) $($package.version)."
            }
        } elseif (!$package.license) { throw "Missing declared license for $($package.name) $($package.version)." }
        [void]$result.Append("`n### $($package.name) $($package.version)`n")
        if ($package.license) { [void]$result.Append("Declared license: $($package.license)`n") }
        foreach ($notice in $notices) {
            $file = Get-PlainFile $notice.FullName
            [void]$result.Append("`n--- $($notice.Name) ---`n")
            [void]$result.Append((Read-BoundedNotice $file))
            [void]$result.Append("`n")
            if ([Text.Encoding]::UTF8.GetByteCount($result.ToString()) -gt 1048576) { throw 'Dependency notice appendix exceeds limit.' }
        }
    }
    return $result.ToString()
}

$sourceCommit = (& git rev-parse HEAD).Trim()
if ($LASTEXITCODE -ne 0 -or $sourceCommit -cnotmatch '^[0-9a-f]{40}$' -or $sourceCommit -cne $env:GITHUB_SHA) {
    throw 'Owned preview requires the actual checked-out main commit.'
}
. ./scripts/native-sdk-tools.ps1
$fxc = Get-GgeSdkTool 'fxc.exe'
if ($env:GGE_FXC -ine $fxc.FullName) { throw 'Owned preview requires the exact CI SDK FXC.' }
$release = (Get-PlainDirectory 'target/x86_64-pc-windows-msvc/release').FullName
$sourceExe = Get-PlainFile (Join-Path $release 'gge-test-harness.exe')
$packer = Get-PlainFile (Join-Path $release 'gge-shader-pack.exe')
$exeSha = Get-Sha $sourceExe.FullName
$temp = Get-PlainDirectory $env:RUNNER_TEMP
$stage = Join-Path $temp.FullName ('gge-owned-cloud-preview-' + [Guid]::NewGuid().ToString('N'))
if (Test-Path -LiteralPath $stage) { throw 'Owned preview stage already exists.' }
[void](New-Item -ItemType Directory -Path $stage)
$bundle = Join-Path $stage 'bundle'
& $packer.FullName build-cloud-temporal-lab --fxc $fxc.FullName --shaders shaders/cloud --out $bundle
if ($LASTEXITCODE -ne 0) { throw 'Owned preview temporal bundle build failed.' }
& $packer.FullName verify-cloud-temporal-lab --bundle $bundle
if ($LASTEXITCODE -ne 0) { throw 'Owned preview temporal bundle verification failed.' }
$bundleFiles = @('manifest.json', 'cloud_temporal_march_cs.dxbc', 'cloud_temporal_resolve_cs.dxbc')
Assert-ExactNames $bundle $bundleFiles
foreach ($name in $bundleFiles) { [void](Get-PlainFile (Join-Path $bundle $name)) }

$exe = Join-Path $stage 'gge-test-harness.exe'
[IO.File]::Copy($sourceExe.FullName, $exe, $false)
if ((Get-Sha $exe) -cne $exeSha -or (Get-Sha $sourceExe.FullName) -cne $exeSha) {
    throw 'Owned preview executable differs from the existing release build.'
}
$relativeFiles = @('gge-test-harness.exe', 'bundle/manifest.json', 'bundle/cloud_temporal_march_cs.dxbc', 'bundle/cloud_temporal_resolve_cs.dxbc')
$hashes = [ordered]@{}
foreach ($relative in $relativeFiles) {
    $hashes[$relative] = Get-Sha (Join-Path $stage $relative)
}
$readmeSource = Get-PlainFile 'crates/test-harness/cloud-preview-artifact.md'
$licenseSource = Get-PlainFile 'LICENSE'
$readme = (Get-Content -Raw -LiteralPath $readmeSource.FullName).TrimEnd()
$readme += "`n`n## Build and SHA-256 inventory`n`n"
$readme += "Source commit: $sourceCommit" + "`n`n"
foreach ($relative in $relativeFiles) {
    $readme += "$($hashes[$relative])  $relative" + "`n"
}
$readme += "`n## VoltCoreLabs license`n`n"
$readme += (Get-Content -Raw -LiteralPath $licenseSource.FullName).TrimEnd() + "`n"
$readme += (Get-LockedNotices)
$readmePath = Join-Path $stage 'README.md'
if (Test-Path -LiteralPath $readmePath) { throw 'Unexpected preview README already exists.' }
[IO.File]::WriteAllText($readmePath, $readme, [Text.UTF8Encoding]::new($false))

# Only the exact closed five-file tree is eligible for upload. No recursive
# source, release, environment, log, PDB or SDK collection.
Assert-ExactNames $stage @('gge-test-harness.exe', 'bundle', 'README.md')
Assert-ExactNames $bundle $bundleFiles
[void](Get-PlainFile $readmePath)
foreach ($relative in $relativeFiles) {
    if ((Get-Sha (Join-Path $stage $relative)) -cne $hashes[$relative]) {
        throw 'Owned preview staged artifact changed.'
    }
}
if ($stage.Contains("`r") -or $stage.Contains("`n")) { throw 'Invalid owned preview output path.' }
"stage=$stage" | Out-File -LiteralPath $env:GITHUB_OUTPUT -Encoding utf8 -Append
Write-Output 'PASS owned cloud preview artifact: exactly 5 files, existing release executable, verified temporal bundle, main-only developer artifact.'
