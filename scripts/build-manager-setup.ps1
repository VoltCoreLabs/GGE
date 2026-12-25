# Build only; this script never installs, invokes Setup or launches GTA.
[CmdletBinding()]
param([switch]$ManagerAlreadyBuilt)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if (![OperatingSystem]::IsWindows() -or [Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne [Runtime.InteropServices.Architecture]::X64) { throw 'The distributable native Setup requires a genuine Windows x64 build host.' }
. (Join-Path $PSScriptRoot 'native-sdk-tools.ps1')
if (Test-Path Env:GPUI_SHADERS_DIR) { throw 'GPUI_SHADERS_DIR precompiled object override is not permitted for this native build.' }
$fxc = Get-GgeSdkTool 'fxc.exe'
$root = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '..')).FullName
$target = Join-Path $root 'target'
$release = Join-Path $target 'x86_64-pc-windows-msvc/release'
$previous = @{}
$keys = @('GGE_SETUP_MANAGER_EXE','GGE_SETUP_MANAGER_SHA256','GGE_SETUP_MANAGER_VERSION','GPUI_FXC_PATH')
foreach ($key in $keys) { $previous[$key] = [Environment]::GetEnvironmentVariable($key,'Process') }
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
Push-Location -LiteralPath $root
try {
    [Environment]::SetEnvironmentVariable('GPUI_FXC_PATH',$fxc.FullName,'Process')
    if (!$ManagerAlreadyBuilt) {
        $managerEvidence = Invoke-GgeNativeReleaseBuild -Package 'gge-manager' -TargetDirectory $target -Fxc $fxc
        Write-GgeManagerEvidence $managerEvidence $release $fxc
    }
    $manager = Get-ExactBinary 'gge-manager.exe'
    $managerHash = (Get-FileHash -LiteralPath $manager.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    $managerEvidence = Read-GgeManagerEvidence $release $managerHash $fxc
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
    # build.rs rejects an absent, wrong-machine, wrong-version or hash-mismatched
    # payload and pins the actual Manager bytes while embedding; no placeholder.
    $setupEvidence = Invoke-GgeNativeReleaseBuild -Package 'gge-setup' -TargetDirectory $target -Fxc $fxc -BundleManager
    $native = Get-ExactBinary 'gge-setup.exe'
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
    Confirm-GgeNativeReleaseEvidence -Receipt $managerEvidence -Package 'gge-manager' -ReleaseDirectory $release -Fxc $fxc
    Confirm-GgeNativeReleaseEvidence -Receipt $setupEvidence -Package 'gge-setup' -ReleaseDirectory $release -Fxc $fxc
    if ((Get-FileHash -LiteralPath $setup.FullName -Algorithm SHA256).Hash.ToLowerInvariant() -cne $setupHash) { throw 'Setup changed during read-only verification.' }
    Write-Output "PASS native Manager-only package: version=$($managerPackage[0].version) managerSha256=$managerHash setupSha256=$setupHash setupBytes=$($setup.Length)"
    Write-Output "Manager: $($manager.FullName)"
    Write-Output "Setup: $($setup.FullName)"
} finally {
    foreach ($key in $keys) { [Environment]::SetEnvironmentVariable($key,$previous[$key],'Process') }
    Pop-Location
}
