# Build only; this script never installs, invokes Setup or launches GTA.
[CmdletBinding(DefaultParameterSetName='ManagerOnly')]
param(
    [switch]$ManagerAlreadyBuilt,
    [Parameter(Mandatory,ParameterSetName='Legacy')][string]$LegacyReleaseRoot,
    [Parameter(Mandatory,ParameterSetName='Legacy')][string]$LegacyReleaseVersion,
    [Parameter(Mandatory,ParameterSetName='Legacy')][string]$LegacyManifestSha256
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if (![OperatingSystem]::IsWindows() -or [Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne [Runtime.InteropServices.Architecture]::X64) { throw 'The distributable native Setup requires a genuine Windows x64 build host.' }
. (Join-Path $PSScriptRoot 'native-sdk-tools.ps1')
if (Test-Path Env:GPUI_SHADERS_DIR) { throw 'GPUI_SHADERS_DIR precompiled object override is not permitted for this native build.' }
$fxc = Get-GgeSdkTool 'fxc.exe'
$root = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '..')).FullName
$target = Join-Path $root 'target'
$release = Join-Path $target 'x86_64-pc-windows-msvc/release'
$legacy = $PSCmdlet.ParameterSetName -ceq 'Legacy'
$previous = @{}
$keys = @('GGE_SETUP_MANAGER_EXE','GGE_SETUP_MANAGER_SHA256','GGE_SETUP_MANAGER_VERSION','GPUI_FXC_PATH',
    'GGE_SETUP_RELEASE_ROOT','GGE_SETUP_RELEASE_VERSION','GGE_SETUP_RELEASE_MANIFEST_SHA256')
foreach ($key in $keys) { $previous[$key] = [Environment]::GetEnvironmentVariable($key,'Process') }
$substitutedDrives = @{}
$driveVolumes = @{}
# Use only the system tools' documented read-only listing operations. Reject
# substituted drives and ambiguous physical volume aliases before any Cargo
# writes. No volume mount/reassignment action exists in this build script.
function Read-SubstitutedDrives {
    $substExe = Join-Path ([Environment]::GetFolderPath('System')) 'subst.exe'
    $lines = @(& $substExe)
    if ($LASTEXITCODE -ne 0) { throw 'Unable to inspect substituted drives.' }
    foreach ($line in $lines) {
        if ([string]::IsNullOrWhiteSpace($line)) { continue }
        if ($line -notmatch '^\s*([A-Za-z]):') { throw 'Unrecognized substituted drive evidence.' }
        $substitutedDrives[$Matches[1].ToUpperInvariant()] = $true
    }
}
function Get-DriveVolume([string]$driveRoot) {
    $key = $driveRoot.ToUpperInvariant()
    if ($substitutedDrives.ContainsKey($key.Substring(0,1))) { throw 'Substituted drive paths are not eligible for Legacy packaging.' }
    if ($driveVolumes.ContainsKey($key)) { return $driveVolumes[$key] }
    $mountvolExe = Join-Path ([Environment]::GetFolderPath('System')) 'mountvol.exe'
    $lines = @(& $mountvolExe $driveRoot '/L' | ForEach-Object { $_.Trim() } | Where-Object { $_ })
    if ($LASTEXITCODE -ne 0 -or $lines.Count -ne 1) { throw 'Unable to verify physical local volume mapping.' }
    $name = $lines[0]
    $prefix = '\\?\Volume{'
    $suffix = '}\'
    if (!$name.StartsWith($prefix,[StringComparison]::OrdinalIgnoreCase) -or !$name.EndsWith($suffix) -or $name.Length -ne ($prefix.Length+36+$suffix.Length)) {
        throw 'Unrecognized physical local volume mapping.'
    }
    $volume = [Guid]::Empty
    if (![Guid]::TryParseExact($name.Substring($prefix.Length,36),'D',[ref]$volume) -or $volume -eq [Guid]::Empty) {
        throw 'Invalid physical local volume identity.'
    }
    $driveVolumes[$key] = $volume
    return $volume
}
# Only explicit Legacy input uses this extra read-only preflight. Walk exact
# local directory components, rejecting aliases/reparse/ambiguous results before
# a Cargo command or writable target directory is created.
function Get-ExactLocalDirectory([string]$path) {
    if (![IO.Path]::IsPathFullyQualified($path)) { throw 'Expected an absolute local drive directory.' }
    $spelling = $path.Replace('/',[IO.Path]::DirectorySeparatorChar)
    $full = [IO.Path]::GetFullPath($spelling)
    $driveRoot = [IO.Path]::GetPathRoot($full)
    if ($driveRoot.Length -ne 3 -or $driveRoot[1] -ne ':' -or
        $driveRoot[2] -ne [IO.Path]::DirectorySeparatorChar -or
        $spelling.TrimEnd([IO.Path]::DirectorySeparatorChar) -cne $full.TrimEnd([IO.Path]::DirectorySeparatorChar)) {
        throw 'Expected an absolute canonical local drive directory.'
    }
    if ([IO.DriveInfo]::new($driveRoot).DriveType -ne [IO.DriveType]::Fixed) { throw 'Expected a fixed local drive.' }
    $null = Get-DriveVolume $driveRoot
    $current = $driveRoot
    $options = [IO.EnumerationOptions]::new()
    $options.MatchType = [IO.MatchType]::Simple
    $options.MatchCasing = [IO.MatchCasing]::CaseInsensitive
    $options.AttributesToSkip = [IO.FileAttributes]0
    $options.IgnoreInaccessible = $false
    $options.RecurseSubdirectories = $false
    foreach ($component in $full.Substring($driveRoot.Length).TrimEnd([IO.Path]::DirectorySeparatorChar).Split([IO.Path]::DirectorySeparatorChar,[StringSplitOptions]::RemoveEmptyEntries)) {
        if ($component.IndexOfAny([char[]]'*?') -ge 0 -or $component.EndsWith(' ') -or $component.EndsWith('.')) { throw 'Noncanonical directory component.' }
        $found = @()
        foreach ($candidate in [IO.Directory]::EnumerateDirectories($current,$component,$options)) {
            $found += $candidate
            if ($found.Count -gt 1) { throw 'Ambiguous directory spelling.' }
        }
        if ($found.Count -ne 1 -or [IO.Path]::GetFileName($found[0]) -cne $component) {
            throw 'Directory must use its exact long spelling, not an alias.'
        }
        $item = Get-Item -LiteralPath $found[0]
        if (!$item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw 'Reparse or non-directory component.' }
        $current = $item.FullName
    }
    return $current
}
function Test-PathOverlap([string]$first,[string]$second) {
    $firstDrive = [IO.Path]::GetPathRoot($first)
    $secondDrive = [IO.Path]::GetPathRoot($second)
    if ((Get-DriveVolume $firstDrive) -ne (Get-DriveVolume $secondDrive)) { return $false }
    # For two drive letters naming one physical volume, refuse rather than
    # letting an alias evade lexical source/target ancestry comparisons.
    if (!$firstDrive.Equals($secondDrive,[StringComparison]::OrdinalIgnoreCase)) { return $true }
    $a = $first.TrimEnd([IO.Path]::DirectorySeparatorChar)
    $b = $second.TrimEnd([IO.Path]::DirectorySeparatorChar)
    return $a.Equals($b,[StringComparison]::OrdinalIgnoreCase) -or
        $a.StartsWith($b+[IO.Path]::DirectorySeparatorChar,[StringComparison]::OrdinalIgnoreCase) -or
        $b.StartsWith($a+[IO.Path]::DirectorySeparatorChar,[StringComparison]::OrdinalIgnoreCase)
}
function Get-ExactBinary([string]$name) {
    $item = Get-Item -LiteralPath (Join-Path $release $name)
    if ($item.Name -cne $name -or $item.PSIsContainer -or $item.Length -le 0 -or $item.Length -gt 1GB -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
        throw "Expected an ordinary bounded release executable at $name."
    }
    $stream = [IO.File]::OpenRead($item.FullName)
    try {
        $reader = [IO.BinaryReader]::new($stream)
        if ($stream.Length -lt 64 -or $reader.ReadUInt16() -ne 0x5a4d) { throw "Not an MZ executable: $name" }
        $stream.Position = 60
        [long]$offset = $reader.ReadUInt32()
        if ($offset -lt 64 -or $offset -gt $stream.Length - 26) { throw "Invalid bounded PE header: $name" }
        $stream.Position = $offset
        if ($reader.ReadUInt32() -ne 0x00004550 -or $reader.ReadUInt16() -ne 0x8664) { throw "Expected an x64 PE executable: $name" }
        $stream.Position = $offset + 22
        if (($reader.ReadUInt16() -band 0x2002) -ne 0x0002 -or $reader.ReadUInt16() -ne 0x020b) { throw "Expected PE32+, executable and not DLL: $name" }
    } finally { $stream.Dispose() }
    $item
}
function Assert-ExactVersion($binary,[string]$version,[string]$product,[string]$originalName) {
    if ($version -notmatch '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$') { throw 'Expected a numeric major.minor.patch package version.' }
    $expected = "$version.0"
    $parts = [version]$expected
    $info = $binary.VersionInfo
    if ($info.FileVersion -cne $expected -or $info.ProductVersion -cne $expected -or
        $info.ProductName -cne $product -or $info.OriginalFilename -cne $originalName -or
        $info.FileMajorPart -ne $parts.Major -or $info.FileMinorPart -ne $parts.Minor -or $info.FileBuildPart -ne $parts.Build -or $info.FilePrivatePart -ne 0 -or
        $info.ProductMajorPart -ne $parts.Major -or $info.ProductMinorPart -ne $parts.Minor -or $info.ProductBuildPart -ne $parts.Build -or $info.ProductPrivatePart -ne 0) {
        throw "Unexpected exact version resource for $($binary.Name)."
    }
}
function Assert-SetupManifest($binary) {
    # Windows SDK manifest extraction only. Never write a manifest into a PE.
    $mt = Get-GgeSdkTool 'mt.exe'
    $temp = [IO.Path]::GetTempFileName()
    try {
        & $mt.FullName '-nologo' "-inputresource:$($binary.FullName);#1" "-out:$temp"
        if ($LASTEXITCODE -ne 0) { throw 'Unable to extract Setup application manifest.' }
        $length = (Get-Item -LiteralPath $temp).Length
        if ($length -le 0 -or $length -gt 64KB) { throw 'Invalid bounded embedded Setup manifest.' }
        $settings = [System.Xml.XmlReaderSettings]::new()
        $settings.DtdProcessing = [System.Xml.DtdProcessing]::Prohibit
        $settings.XmlResolver = $null
        $settings.MaxCharactersInDocument = 64KB
        $reader = [System.Xml.XmlReader]::Create($temp,$settings)
        try {
            $xml = [System.Xml.XmlDocument]::new()
            $xml.XmlResolver = $null
            $xml.Load($reader)
        } finally { $reader.Dispose() }
        $levels = $xml.SelectNodes("//*[local-name()='requestedExecutionLevel']")
        if ($levels.Count -ne 1 -or $levels[0].NamespaceURI -cne 'urn:schemas-microsoft-com:asm.v3' -or
            $levels[0].GetAttribute('level') -cne 'asInvoker' -or $levels[0].GetAttribute('uiAccess') -cne 'false') {
            throw 'Setup must declare exactly one asInvoker execution level with uiAccess=false in its embedded manifest.'
        }
        Write-Output 'PASS actual embedded Setup manifest: requestedExecutionLevel=asInvoker uiAccess=false'
    } finally { [IO.File]::Delete($temp) }
}
# A signed source must not be equal to, inside, or an ancestor of *any*
# writable Legacy target. Legacy packaging never builds the Manager itself.
$legacySource = $null
$legacyParent = $null
if ($legacy) {
    if (!$ManagerAlreadyBuilt) { throw 'Explicit Legacy packaging requires -ManagerAlreadyBuilt; no Manager target writes are permitted.' }
    if ($LegacyReleaseVersion -cnotmatch '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$' -or
        $LegacyManifestSha256 -cnotmatch '^[0-9a-f]{64}$') {
        throw 'Legacy packaging requires an exact canonical version and lowercase manifest SHA-256.'
    }
    Read-SubstitutedDrives
    $legacySource = Get-ExactLocalDirectory $LegacyReleaseRoot
    $target = Get-ExactLocalDirectory $target
    $legacyParent = Join-Path $target 'legacy-release'
    if (Test-Path -LiteralPath $legacyParent) { $legacyParent = Get-ExactLocalDirectory $legacyParent }
    if (Test-PathOverlap $legacySource $legacyParent) { throw 'Signed release source overlaps the writable Legacy build target.' }
    foreach ($cachePath in @(
        $(if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path ([Environment]::GetFolderPath('UserProfile')) '.cargo' }),
        $(if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path ([Environment]::GetFolderPath('UserProfile')) '.rustup' })
    )) {
        if (![IO.Path]::IsPathFullyQualified($cachePath)) { throw 'Legacy packaging requires absolute toolchain cache paths.' }
        $toolHome = Get-ExactLocalDirectory $cachePath
        if (Test-PathOverlap $legacySource $toolHome) { throw 'Signed release source overlaps a writable toolchain cache.' }
    }
    # mt.exe extraction and the Windows compiler/linker also use temporary
    # directories. Never permit the selected source to intersect any of them.
    $temporary = @([IO.Path]::GetTempPath())
    foreach ($value in @($env:TEMP,$env:TMP,$env:TMPDIR)) {
        if (![string]::IsNullOrWhiteSpace($value)) { $temporary += $value }
    }
    foreach ($directory in $temporary) {
        if (![IO.Path]::IsPathFullyQualified($directory)) { throw 'Legacy packaging requires absolute temporary paths.' }
        $tempPath = Get-ExactLocalDirectory $directory
        if (Test-PathOverlap $legacySource $tempPath) { throw 'Signed release source overlaps a writable temporary directory.' }
    }
}
Push-Location -LiteralPath $root
try {
    [Environment]::SetEnvironmentVariable('GPUI_FXC_PATH',$fxc.FullName,'Process')
    if (!$ManagerAlreadyBuilt) {
        $managerEvidence = Invoke-GgeNativeReleaseBuild -Package 'gge-manager' -TargetDirectory $target -Fxc $fxc
        Write-GgeManagerEvidence $managerEvidence $release $fxc
    }
    $manager = Get-ExactBinary 'gge-manager.exe'
    $managerHash = (Get-FileHash -LiteralPath $manager.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    $managerRelease = $release
    $managerEvidence = Read-GgeManagerEvidence $managerRelease $managerHash $fxc
    $metadataText = & cargo metadata --locked --no-deps --format-version 1
    if ($LASTEXITCODE -ne 0) { throw 'Cargo package metadata failed.' }
    $metadata = $metadataText | ConvertFrom-Json
    $managerPackage = @($metadata.packages | Where-Object name -CEQ 'gge-manager')
    $setupPackage = @($metadata.packages | Where-Object name -CEQ 'gge-setup')
    if ($managerPackage.Count -ne 1 -or $setupPackage.Count -ne 1 -or $managerPackage[0].version -cne $setupPackage[0].version) { throw 'Expected one exact matching Manager/Setup package version.' }
    Assert-ExactVersion $manager $managerPackage[0].version 'GGE Manager' 'gge-manager.exe'
    [Environment]::SetEnvironmentVariable('GGE_SETUP_MANAGER_EXE',$manager.FullName,'Process')
    [Environment]::SetEnvironmentVariable('GGE_SETUP_MANAGER_SHA256',$managerHash,'Process')
    [Environment]::SetEnvironmentVariable('GGE_SETUP_MANAGER_VERSION',$managerPackage[0].version,'Process')
    # The optional Legacy flavor has a distinct build output. Never reuse or
    # overwrite an old Setup executable and never fall back to Manager-only.
    if ($legacy) {
        foreach ($directory in @($target,$legacyParent)) {
            if (Test-Path -LiteralPath $directory) {
                $item = Get-Item -LiteralPath $directory
                if (!$item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
                    throw 'Legacy build output namespace must be ordinary workspace directories, never a link.'
                }
            } else {
                New-Item -ItemType Directory -Path $directory -ErrorAction Stop | Out-Null
            }
        }
        # A unique, freshly created target directory is mandatory for each
        # qualification attempt. No stale Cargo OUT_DIR/rlib can stand in for
        # a freshly pinned read of the selected package source.
        $target = Join-Path $legacyParent ('attempt-' + [Guid]::NewGuid().ToString('N'))
        if (Test-Path -LiteralPath $target) { throw 'Legacy target attempt collision.' }
        New-Item -ItemType Directory -Path $target -ErrorAction Stop | Out-Null
        $release = Join-Path $target 'x86_64-pc-windows-msvc/release'
        Write-Output "Legacy fresh build target: $target"
        [Environment]::SetEnvironmentVariable('GGE_SETUP_RELEASE_ROOT',$legacySource,'Process')
        [Environment]::SetEnvironmentVariable('GGE_SETUP_RELEASE_VERSION',$LegacyReleaseVersion,'Process')
        [Environment]::SetEnvironmentVariable('GGE_SETUP_RELEASE_MANIFEST_SHA256',$LegacyManifestSha256,'Process')
    }
    # build.rs rejects an absent, wrong-machine, wrong-version or hash-mismatched
    # Manager payload. Legacy feature also verifies the exact signed package with
    # compiled production trust before generating either embedded payload.
    if ($legacy) {
        $setupEvidence = Invoke-GgeNativeReleaseBuild -Package 'gge-setup' -TargetDirectory $target -Fxc $fxc -BundleLegacyRelease
    } else {
        $setupEvidence = Invoke-GgeNativeReleaseBuild -Package 'gge-setup' -TargetDirectory $target -Fxc $fxc -BundleManager
    }
    $native = Get-ExactBinary 'gge-setup.exe'
    if ($legacy -and $native.Length -gt 512MB) { throw 'Legacy Setup exceeds the existing maintenance executable size limit.' }
    $setupHash = (Get-FileHash -LiteralPath $native.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    if ((Get-FileHash -LiteralPath $manager.FullName -Algorithm SHA256).Hash.ToLowerInvariant() -cne $managerHash) { throw 'Built Manager changed during Setup build.' }
    $aliasPath = Join-Path $release 'Setup.exe'
    if (!(Test-Path -LiteralPath $aliasPath)) { [IO.File]::Copy($native.FullName,$aliasPath,$false) }
    $setup = Get-ExactBinary 'Setup.exe'
    if ((Get-FileHash -LiteralPath $setup.FullName -Algorithm SHA256).Hash.ToLowerInvariant() -cne $setupHash -or $setup.Length -ne $native.Length) {
        throw 'Setup.exe is a stale or different artifact. Remove only that explicitly owned build output before rebuilding; do not overwrite an unexplained executable.'
    }
    Assert-ExactVersion $setup $setupPackage[0].version 'GGE Manager Setup' 'Setup.exe'
    Assert-SetupManifest $setup
    Confirm-GgeNativeReleaseEvidence -Receipt $managerEvidence -Package 'gge-manager' -ReleaseDirectory $managerRelease -Fxc $fxc
    Confirm-GgeNativeReleaseEvidence -Receipt $setupEvidence -Package 'gge-setup' -ReleaseDirectory $release -Fxc $fxc
    if ((Get-FileHash -LiteralPath $setup.FullName -Algorithm SHA256).Hash.ToLowerInvariant() -cne $setupHash) { throw 'Setup changed during read-only verification.' }
    if ($legacy) {
        Write-Output "PASS signed embedded Legacy packaging (read-only; game installation unavailable): release=$LegacyReleaseVersion manifestSha256=$LegacyManifestSha256 managerSha256=$managerHash setupSha256=$setupHash setupBytes=$($setup.Length)"
    } else {
        Write-Output "PASS native Manager-only package: version=$($managerPackage[0].version) managerSha256=$managerHash setupSha256=$setupHash setupBytes=$($setup.Length)"
    }
    Write-Output "Manager: $($manager.FullName)"
    Write-Output "Setup: $($setup.FullName)"
} finally {
    foreach ($key in $keys) { [Environment]::SetEnvironmentVariable($key,$previous[$key],'Process') }
    Pop-Location
}
