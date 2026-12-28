# Windows CI only. Build and package the exact selected developer qualification
# binaries after the existing successful main-push checks. Never run hardware.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -cne 'true' -or $env:GITHUB_EVENT_NAME -cne 'push' -or $env:GITHUB_REF -cne 'refs/heads/main' -or $env:RUNNER_OS -cne 'Windows') {
    throw 'Owned hardware qualification packaging requires successful Windows main-push CI.'
}

function Get-PlainFile([string]$Path) {
    $file = Get-Item -LiteralPath $Path -Force
    if ($file.PSIsContainer -or $file.Length -le 0 -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
        throw 'Owned qualification requires a nonempty ordinary file.'
    }
    [void](Get-PlainDirectory $file.Directory.FullName)
    return $file
}
function Get-PlainDirectory([string]$Path) {
    $dir = Get-Item -LiteralPath $Path -Force
    if (!$dir.PSIsContainer -or ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
        throw 'Owned qualification requires an ordinary directory.'
    }
    # Verify the full lexical ancestry before allowing a release/source,
    # registry, stage or other directory to authorize file reads or writes.
    for ($ancestor = $dir.Parent; $null -ne $ancestor; $ancestor = $ancestor.Parent) {
        if (($ancestor.Attributes -band [IO.FileAttributes]::Directory) -eq 0 -or ($ancestor.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw 'Owned qualification directory ancestry contains a reparse point or non-directory.'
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
    if ($children.Count -ne $Names.Count) { throw 'Unexpected owned qualification inventory count.' }
    foreach ($name in $Names) {
        if (@($children | Where-Object Name -CEQ $name).Count -ne 1) {
            throw 'Unexpected owned qualification inventory name.'
        }
    }
}

function Get-SourceStamp {
    $commit = (& git rev-parse --verify HEAD).Trim()
    if ($LASTEXITCODE -ne 0 -or $commit -cnotmatch '^[0-9a-f]{40}$' -or $commit -cne $env:GITHUB_SHA) { throw 'Unexpected actual checkout commit.' }
    $tree = (& git rev-parse 'HEAD^{tree}').Trim()
    if ($LASTEXITCODE -ne 0 -or $tree -cnotmatch '^[0-9a-f]{40}$') { throw 'Unexpected checkout tree.' }
    $dirty = @(& git status --porcelain=v1 --untracked-files=all)
    if ($LASTEXITCODE -ne 0 -or $dirty.Count -ne 0) { throw 'Qualification source checkout is not clean.' }
    $version = (& rustc --version).Trim()
    if ($LASTEXITCODE -ne 0 -or $version -cnotmatch '^rustc 1\.100\.1 \([0-9a-f]{9,40} [0-9]{4}-[0-9]{2}-[0-9]{2}\)$') { throw 'Expected actual pinned Rust 1.100.1.' }
    return [pscustomobject]@{ commit = $commit; tree = $tree; lock = (Get-Sha 'Cargo.lock'); version = $version }
}

function Assert-PE([string]$Path) {
    $file = Get-PlainFile $Path
    if ($file.Length -gt 134217728 -or $file.Length -lt 256) { throw 'Qualification executable size refused.' }
    $stream = [IO.File]::Open($file.FullName, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    try {
        $reader = [IO.BinaryReader]::new($stream)
        if ($reader.ReadUInt16() -ne 0x5a4d) { throw 'Invalid DOS header.' }
        $stream.Position = 0x3c
        $offset = $reader.ReadUInt32()
        if ($offset -lt 0x40 -or [long]$offset + 136 -gt $stream.Length) { throw 'Invalid PE offset.' }
        $stream.Position = $offset
        if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne 0x8664 -or $reader.ReadUInt16() -eq 0) { throw 'Expected a native x64 PE.' }
        $stream.Position = [long]$offset + 20
        $optional = $reader.ReadUInt16()
        $flags = $reader.ReadUInt16()
        if ($optional -lt 112 -or [long]$offset + 24 + $optional -gt $stream.Length -or ($flags -band 2) -eq 0 -or ($flags -band 0x2000) -ne 0 -or $reader.ReadUInt16() -ne 0x20b) { throw 'Expected a PE32+ executable, not a DLL.' }
    } finally { $stream.Dispose() }
    return $file
}

function Get-ExactRoot($metadata, [string]$Name, [string]$RelativeManifest) {
    $expected = (Get-PlainFile $RelativeManifest).FullName
    $roots = @($metadata.packages | Where-Object { $_.name -ceq $Name -and !$_.source -and [IO.Path]::GetFullPath($_.manifest_path) -ieq $expected })
    if ($roots.Count -ne 1) { throw "Expected one exact local package root: $Name." }
    return $roots[0]
}
function Get-CargoArtifacts([string[]]$CargoArgs) {
    # Actual compiler-artifact JSON even for fresh cache entries.
    # No release directory traversal, glob, newest-file or mtime heuristics.
    $artifacts = @(& cargo @CargoArgs | ForEach-Object {
        $event = ConvertFrom-Json -InputObject $_ -Depth 100
        if ($event.reason -ceq 'compiler-artifact') { $event }
    })
    if ($LASTEXITCODE -ne 0) { throw 'Exact locked qualification binary build failed.' }
    return $artifacts
}
function Select-Artifact($Artifacts, $Package, [string]$Name, [string]$Kind, [bool]$TestProfile, [string]$Release) {
    $candidates = @($Artifacts | Where-Object { $_.package_id -ceq $Package.id -and $_.target.name -ceq $Name -and $_.executable })
    if ($candidates.Count -ne 1) { throw "Expected exactly one executable compiler artifact: $Name." }
    $candidate = $candidates[0]
    if (@($candidate.target.kind).Count -ne 1 -or $candidate.target.kind[0] -cne $Kind -or $candidate.profile.test -isnot [bool] -or $candidate.profile.test -ne $TestProfile -or [IO.Path]::GetFullPath($candidate.manifest_path) -ine [IO.Path]::GetFullPath($Package.manifest_path)) { throw "Unexpected exact artifact target/profile/package manifest: $Name." }
    $sourceDirectory = if ($TestProfile) { 'tests' } else { 'examples' }
    $expectedSource = (Get-PlainFile (Join-Path ([IO.Path]::GetDirectoryName($Package.manifest_path)) "$sourceDirectory/$Name.rs")).FullName
    if ([IO.Path]::GetFullPath($candidate.target.src_path) -ine $expectedSource) { throw "Unexpected exact Cargo target source: $Name." }
    $path = [IO.Path]::GetFullPath($candidate.executable)
    if (@($candidate.filenames | Where-Object { [IO.Path]::GetFullPath($_) -ieq $path }).Count -ne 1) { throw "Executable not listed exactly once by Cargo: $Name." }
    if ($TestProfile) {
        # Cargo 1.100 organizes intermediate artifacts by package and build
        # unit. Both the directory and hashed test executable identify that
        # same unit. Admit only these two exact rooted layouts; never search.
        $testFile = [regex]::Match([IO.Path]::GetFileName($path), ('\A' + [regex]::Escape($Name) + '-(?<unit>[0-9a-f]{16})\.exe\z'))
        if (!$testFile.Success) { throw "Unexpected test artifact path: $Name." }
        $unit = $testFile.Groups['unit'].Value
        $legacy = [IO.Path]::GetFullPath((Join-Path $Release 'deps'))
        $byUnit = [IO.Path]::GetFullPath((Join-Path $Release "build/$($Package.name)/$unit/out"))
        $directory = [IO.Path]::GetDirectoryName($path)
        if (-not ([string]::Equals($directory, $legacy, [StringComparison]::OrdinalIgnoreCase)) -and -not ([string]::Equals($directory, $byUnit, [StringComparison]::OrdinalIgnoreCase))) { throw "Unexpected test artifact path: $Name." }
    } elseif ($path -ine [IO.Path]::GetFullPath((Join-Path $Release "examples/$Name.exe"))) { throw "Unexpected example artifact path: $Name." }
    return (Assert-PE $path)
}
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
function Get-LockedNotices($metadata, $roots) {
    $repo = (Get-PlainDirectory '.').FullName.TrimEnd([IO.Path]::DirectorySeparatorChar)
    if ($roots.Count -ne 2 -or !$metadata.resolve) { throw 'Expected exact locked qualification dependency roots.' }

    $nodes = [System.Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    $packages = [System.Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    foreach ($node in $metadata.resolve.nodes) { $nodes.Add($node.id, $node) }
    foreach ($package in $metadata.packages) { $packages.Add($package.id, $package) }
    $seen = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $pending = [System.Collections.Generic.Queue[string]]::new()
    $rootIds = [System.Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($root in $roots) { [void]$rootIds.Add($root.id); $pending.Enqueue($root.id) }
    while ($pending.Count -gt 0) {
        $id = $pending.Dequeue()
        if (!$seen.Add($id)) { continue }
        if ($seen.Count -gt 256 -or !$nodes.ContainsKey($id) -or !$packages.ContainsKey($id)) {
            throw 'Unexpected locked dependency closure.'
        }
        foreach ($dep in $nodes[$id].deps) {
            if (@($dep.dep_kinds | Where-Object { $null -eq $_.kind -or $_.kind -ceq 'build' -or ($rootIds.Contains($id) -and $_.kind -ceq 'dev') }).Count -gt 0) {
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
    [void]$result.Append("`n## Locked dependency notices`n`nThese are the available conventional notice texts from the locked Windows-target qualification roots (normal/build plus direct root dev dependencies). No public-release license sufficiency is asserted.`n")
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


$before = Get-SourceStamp
$runnerSource = Get-PlainFile 'scripts/run-owned-hardware-qualification.ps1'
$tokens = $null
$parseErrors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($runnerSource.FullName, [ref]$tokens, [ref]$parseErrors)
if ($null -eq $ast -or ($null -ne $parseErrors -and $parseErrors.Count -ne 0)) { throw 'Packaged manual runner PowerShell syntax refused.' }
$metadataJson = & cargo metadata --offline --locked --format-version 1 --filter-platform x86_64-pc-windows-msvc
if ($LASTEXITCODE -ne 0) { throw 'Locked Windows-target metadata failed.' }
$metadata = ConvertFrom-Json -InputObject ($metadataJson -join [char]10) -Depth 100
$gfx = Get-ExactRoot $metadata 'gge-gfx-d3d11' 'crates/gfx-d3d11/Cargo.toml'
$harness = Get-ExactRoot $metadata 'gge-test-harness' 'crates/test-harness/Cargo.toml'
$testNames = @('owned_lifecycle', 'pass_state', 'post_state')
$testArtifacts = @(Get-CargoArtifacts @('test', '--offline', '--locked', '--release', '--no-run', '--target', 'x86_64-pc-windows-msvc', '-p', 'gge-gfx-d3d11', '--test', 'owned_lifecycle', '--test', 'pass_state', '--test', 'post_state', '--message-format=json-render-diagnostics'))
$exampleArtifacts = @(Get-CargoArtifacts @('build', '--offline', '--locked', '--release', '--target', 'x86_64-pc-windows-msvc', '-p', 'gge-test-harness', '--example', 'owned_resource_qualification', '--message-format=json-render-diagnostics'))
$release = (Get-PlainDirectory 'target/x86_64-pc-windows-msvc/release').FullName
$sources = [ordered]@{}
foreach ($name in $testNames) { $sources["$name.exe"] = Select-Artifact $testArtifacts $gfx $name 'test' $true $release }
$sources['owned_resource_qualification.exe'] = Select-Artifact $exampleArtifacts $harness 'owned_resource_qualification' 'example' $false $release
$sources['run-owned-hardware-qualification.ps1'] = $runnerSource

$temp = Get-PlainDirectory $env:RUNNER_TEMP
$stage = Join-Path $temp.FullName ('gge-owned-hardware-qualification-' + [Guid]::NewGuid().ToString('N'))
if (Test-Path -LiteralPath $stage) { throw 'Qualification stage already exists.' }
[void](New-Item -ItemType Directory -Path $stage)
[void](Get-PlainDirectory $stage)
$hashes = [ordered]@{}
foreach ($name in $sources.Keys) {
    $source = $sources[$name]
    $hash = Get-Sha $source.FullName
    $destination = Join-Path $stage $name
    [IO.File]::Copy($source.FullName, $destination, $false)
    if ((Get-Sha $destination) -cne $hash -or (Get-Sha $source.FullName) -cne $hash) { throw 'Exact staged qualification file changed.' }
    if ($name.EndsWith('.exe', [StringComparison]::Ordinal)) { [void](Assert-PE $destination) }
    $hashes[$name] = $hash
}
$lf = [string][char]10
$readme = (Get-Content -Raw -LiteralPath (Get-PlainFile 'crates/test-harness/owned-hardware-qualification-artifact.md').FullName).TrimEnd()
$readme += $lf + $lf + '## Exact build inventory' + $lf + $lf
$readme += "Source commit: $($before.commit)" + $lf + "Source tree: $($before.tree)" + $lf + "Cargo.lock SHA-256: $($before.lock)" + $lf + "Toolchain: $($before.version)" + $lf + 'Target: x86_64-pc-windows-msvc' + $lf + $lf
foreach ($name in $hashes.Keys) { $readme += "$($hashes[$name])  $name" + $lf }
$readme += $lf + '## VoltCoreLabs license' + $lf + $lf
$readme += (Get-Content -Raw -LiteralPath (Get-PlainFile 'LICENSE').FullName).TrimEnd() + $lf
$readme += (Get-LockedNotices $metadata @($gfx, $harness))
$readmePath = Join-Path $stage 'README.md'
$utf8 = [Text.UTF8Encoding]::new($false, $true)
[IO.File]::WriteAllText($readmePath, $readme, $utf8)
$hashes['README.md'] = Get-Sha $readmePath
$manifest = @(
    'GGE_OWNED_HARDWARE_QUALIFICATION_BUNDLE_V1',
    "source_commit=$($before.commit)",
    "source_tree=$($before.tree)",
    "cargo_lock_sha256=$($before.lock)",
    'rustc_version=1.100.1',
    'target=x86_64-pc-windows-msvc',
    'scope=unsigned_developer_owned_not_hardware_acceptance'
)
foreach ($name in $hashes.Keys) {
    $file = Get-PlainFile (Join-Path $stage $name)
    $manifest += "sha256=$($hashes[$name]),bytes=$($file.Length),file=$name"
}
$manifestPath = Join-Path $stage 'manifest.txt'
[IO.File]::WriteAllText($manifestPath, ($manifest -join $lf) + $lf, $utf8)
Assert-ExactNames $stage @('owned_lifecycle.exe', 'pass_state.exe', 'post_state.exe', 'owned_resource_qualification.exe', 'run-owned-hardware-qualification.ps1', 'README.md', 'manifest.txt')
[void](Get-PlainFile $manifestPath)
foreach ($name in $hashes.Keys) {
    if ((Get-Sha (Join-Path $stage $name)) -cne $hashes[$name]) { throw 'Final staged qualification file drift.' }
    if ($sources.Contains($name) -and (Get-Sha $sources[$name].FullName) -cne $hashes[$name]) { throw 'Original selected artifact drift.' }
}
$after = Get-SourceStamp
if ($after.commit -cne $before.commit -or $after.tree -cne $before.tree -or $after.lock -cne $before.lock -or $after.version -cne $before.version) { throw 'Source/tree/lock/toolchain changed during qualification packaging.' }
if ($stage.Contains([char]13) -or $stage.Contains([char]10)) { throw 'Invalid qualification stage output path.' }
"stage=$stage" | Out-File -LiteralPath $env:GITHUB_OUTPUT -Encoding utf8 -Append
Write-Output 'PASS owned hardware qualification developer artifact: exact four x64 executables, runner, README, manifest; no hardware execution.'
