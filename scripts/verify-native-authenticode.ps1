# Real hosted Windows offline Authenticode observation of explicit ordinary
# byte-identical copies, not signing, trust installation, release authorization
# or an assertion about a physical consumer/game machine.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$ManagerExe,
    [Parameter(Mandatory)][string]$SetupExe,
    [Parameter(Mandatory)][string]$QualifierExe
)
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
if(![OperatingSystem]::IsWindows() -or $env:GITHUB_ACTIONS -cne 'true' -or
   $env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:RUNNER_OS -cne 'Windows'){
    throw 'Actual native release-copy qualification is hosted Windows only.'
}
. (Join-Path $PSScriptRoot 'native-sdk-tools.ps1')
function Ordinary-Directory([string]$path){
    $item=Get-Item -LiteralPath $path
    if(!$item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Expected ordinary directory.'}
    $ancestor=$item
    for($i=0;$null -ne $ancestor;$i++){
        if($i -ge 32 -or ($ancestor.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Unexpected directory ancestry.'}
        $ancestor=$ancestor.Parent
    }
    return $item
}
function Exact-Binary([string]$path,[string]$parent,[string]$name){
    $item=Get-Item -LiteralPath $path
    if($item.PSIsContainer -or $item.Name -cne $name -or $item.Directory.FullName -ine $parent -or
       $item.Length -le 0 -or $item.Length -gt 512MB -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){
        throw "Expected exact ordinary built $name."
    }
    $streams=@(Get-Item -LiteralPath $item.FullName -Stream *)
    if($streams.Count -ne 1 -or $streams[0].Stream -cne ':$DATA' -or $streams[0].Length -ne $item.Length){throw 'Unexpected release artifact streams.'}
    return $item
}
function Stream-Hash($stream){
    $stream.Position=0
    return [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream)).ToLowerInvariant()
}
function Assert-UnsignedPe($stream){
    # The PE security data-directory entry is a file offset (not RVA).
    # Our actual development artifacts are unsigned, so both fields must be 0.
    if($stream.Length -lt 256){throw 'Short PE artifact.'}
    $reader=[IO.BinaryReader]::new($stream,[Text.Encoding]::ASCII,$true)
    try{
        $stream.Position=0
        if($reader.ReadUInt16() -ne 0x5a4d){throw 'Invalid DOS header.'}
        $stream.Position=0x3c
        $offset=[long]$reader.ReadUInt32()
        if($offset -lt 64 -or $offset -gt 1MB -or $offset+24+152 -gt $stream.Length){throw 'Invalid PE offset.'}
        $stream.Position=$offset
        if($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne 0x8664){throw 'Expected actual x64 PE.'}
        $stream.Position=$offset+20
        $optionalSize=$reader.ReadUInt16()
        if($optionalSize -lt 152 -or $offset+24+$optionalSize -gt $stream.Length){throw 'Missing bounded PE32+ optional header.'}
        $optional=$offset+24
        $stream.Position=$optional
        if($reader.ReadUInt16() -ne 0x20b){throw 'Expected PE32+.'}
        $stream.Position=$optional+108
        if($reader.ReadUInt32() -lt 5){throw 'Missing PE security directory.'}
        $stream.Position=$optional+144
        if($reader.ReadUInt32() -ne 0 -or $reader.ReadUInt32() -ne 0){throw 'Unexpected certificate table in unsigned development artifact.'}
    }finally{$reader.Dispose()}
}
function Version-Of($item,[string]$product,[string]$original){
    $v=$item.VersionInfo
    if($v.ProductName -cne $product -or $v.OriginalFilename -cne $original -or
       $v.FileVersion -cne $v.ProductVersion -or $v.FileVersion -cnotmatch '^(0|[1-9][0-9]{0,4})\.(0|[1-9][0-9]{0,4})\.(0|[1-9][0-9]{0,4})\.(0|[1-9][0-9]{0,4})$'){
        throw 'Unexpected exact PE version/product identity.'
    }
    $parts=@($v.FileVersion.Split('.')|ForEach-Object{[UInt16]$_})
    if($parts[0] -ne $v.FileMajorPart -or $parts[1] -ne $v.FileMinorPart -or $parts[2] -ne $v.FileBuildPart -or $parts[3] -ne $v.FilePrivatePart -or
       $parts[0] -ne $v.ProductMajorPart -or $parts[1] -ne $v.ProductMinorPart -or $parts[2] -ne $v.ProductBuildPart -or $parts[3] -ne $v.ProductPrivatePart){throw 'PE numeric/text version mismatch.'}
    return [pscustomobject]@{Text=$v.FileVersion;Parts=$parts}
}
function Invoke-UnsignedCopyQualification([string]$role,[string]$versionText,[long]$length,[string]$hash){
    $raw=@(& $qualifier.FullName $work $role $versionText ([string]$length) $hash)
    if($LASTEXITCODE -ne 0 -or $raw.Count -ne 1 -or ([string]$raw[0]).Length -gt 4096){throw 'Native read-only qualification failed or returned unexpected output.'}
    $receipt=ConvertFrom-Json -InputObject ([string]$raw[0]) -Depth 4
    $keys=($receipt.PSObject.Properties.Name | Sort-Object -CaseSensitive) -join '|'
    if($keys -cne 'artifact_role|bytes|cache_only|close_status|copy_scope_id|disposition|production_publisher_approved|qualification_scope|schema_version|secondary_signatures|sha256|signer_certificate_sha256|verify_status|version' -or
       $receipt.schema_version -ne 1 -or $receipt.artifact_role -cne $role -or
       $receipt.qualification_scope -cne 'explicit_byte_identical_release_copy' -or
       $receipt.copy_scope_id -cnotmatch '^[0-9a-f]{32}$' -or
       ($receipt.version -join '.') -cne $versionText -or $receipt.bytes -cne ([string]$length) -or
       $receipt.sha256 -cne $hash -or $receipt.cache_only -isnot [bool] -or !$receipt.cache_only -or
       $receipt.production_publisher_approved -isnot [bool] -or $receipt.production_publisher_approved -or
       (!($receipt.verify_status -is [int] -or $receipt.verify_status -is [long])) -or $receipt.verify_status -eq 0 -or
       $receipt.verify_status -lt [Int32]::MinValue -or $receipt.verify_status -gt [Int32]::MaxValue -or $receipt.close_status -ne 0 -or $null -ne $receipt.signer_certificate_sha256 -or
       $receipt.disposition -cnotin @('no_signature_observed','offline_chain_or_revocation_unavailable','os_trust_refused')){
        throw 'Unexpected actual unsigned release-copy trust observation.'
    }
    return $receipt
}
if([string]::IsNullOrWhiteSpace($env:GITHUB_WORKSPACE) -or [string]::IsNullOrWhiteSpace($env:RUNNER_TEMP)){throw 'Missing hosted root.'}
$release=Ordinary-Directory (Join-Path $env:GITHUB_WORKSPACE 'target/x86_64-pc-windows-msvc/release')
$examples=Ordinary-Directory (Join-Path $release.FullName 'examples')
$manager=Exact-Binary $ManagerExe $release.FullName 'gge-manager.exe'
$setup=Exact-Binary $SetupExe $release.FullName 'Setup.exe'
$nativeSetup=Exact-Binary (Join-Path $release.FullName 'gge-setup.exe') $release.FullName 'gge-setup.exe'
$qualifier=Exact-Binary $QualifierExe $examples.FullName 'qualify_native_release.exe'
$qualifierHash=(Get-FileHash -LiteralPath $qualifier.FullName -Algorithm SHA256).Hash
$managerVersion=Version-Of $manager 'GGE Manager' 'gge-manager.exe'
$setupVersion=Version-Of $setup 'GGE Manager Setup' 'Setup.exe'
if($managerVersion.Text -cne $setupVersion.Text){throw 'Unexpected Manager/Setup version mismatch.'}
$fxc=Get-GgeSdkTool -Name fxc.exe
$temp=Ordinary-Directory $env:RUNNER_TEMP
$work=Join-Path $temp.FullName ('gge-authenticode-copy-'+[guid]::NewGuid().ToString('N'))
if(Test-Path -LiteralPath $work){throw 'Fresh owned qualification directory required.'}
[void][IO.Directory]::CreateDirectory($work)
[void](Ordinary-Directory $work)
$managerStream=$null;$setupStream=$null;$nativeSetupStream=$null
$receipts=@()
$copies=@()
$verified=$false
try{
    # Hold the exact original bytes against writes/deletes while observing and
    # constructing only two fresh copy leaves. No original executable is launched.
    $managerStream=[IO.File]::Open($manager.FullName,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
    $setupStream=[IO.File]::Open($setup.FullName,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
    $nativeSetupStream=[IO.File]::Open($nativeSetup.FullName,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
    Assert-UnsignedPe $managerStream;Assert-UnsignedPe $setupStream;Assert-UnsignedPe $nativeSetupStream
    $managerHash=Stream-Hash $managerStream
    $setupHash=Stream-Hash $setupStream
    if($nativeSetupStream.Length -ne $setupStream.Length -or (Stream-Hash $nativeSetupStream) -cne $setupHash){throw 'Setup alias differs from actual built image.'}
    [void](Read-GgeManagerEvidence $release.FullName $managerHash $fxc)
    foreach($row in @(
        [pscustomobject]@{Role='manager';Name='gge-manager.exe';Stream=$managerStream;Hash=$managerHash;Version=$managerVersion},
        [pscustomobject]@{Role='setup';Name='Setup.exe';Stream=$setupStream;Hash=$setupHash;Version=$setupVersion}
    )){
        $path=Join-Path $work $row.Name
        $stream=[IO.File]::Open($path,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
        try{$row.Stream.Position=0;$row.Stream.CopyTo($stream,65536);$stream.Flush($true)}finally{$stream.Dispose()}
        $copy=Exact-Binary $path $work $row.Name
        if($copy.Length -ne $row.Stream.Length -or (Get-FileHash -LiteralPath $copy.FullName -Algorithm SHA256).Hash.ToLowerInvariant() -cne $row.Hash){throw 'Fresh release copy differs from original bytes.'}
        $copies+=[pscustomobject]@{Path=$copy.FullName;Hash=$row.Hash;Length=$copy.Length;Role=$row.Role;Version=$row.Version.Text}
        $receipt=Invoke-UnsignedCopyQualification $row.Role $row.Version.Text $copy.Length $row.Hash
        $receipts+=$receipt
    }
    if($receipts.Count -ne 2 -or $receipts[0].copy_scope_id -ceq $receipts[1].copy_scope_id -or
       (Stream-Hash $managerStream) -cne $managerHash -or (Stream-Hash $setupStream) -cne $setupHash -or
       (Stream-Hash $nativeSetupStream) -cne $setupHash -or
       (Get-FileHash -LiteralPath $qualifier.FullName -Algorithm SHA256).Hash -cne $qualifierHash){throw 'Final exact original/copy identity comparison failed.'}
    [void](Read-GgeManagerEvidence $release.FullName $managerHash $fxc)
    for($i=0;$i -lt $copies.Count;$i++){
        $copy=$copies[$i]
        $item=Get-Item -LiteralPath $copy.Path
        if($item.Length -ne $copy.Length -or (Get-FileHash -LiteralPath $copy.Path -Algorithm SHA256).Hash.ToLowerInvariant() -cne $copy.Hash){throw 'Qualification copy changed.'}
        # Reopen through the actual native verifier, not just path/hash:
        # exact held NTFS file ID, one link, no alternate data streams, PE
        # and raw offline observation must still match. Any mismatch leaves
        # every fixture copy untouched. This is not a same-user race defense.
        $rechecked=Invoke-UnsignedCopyQualification $copy.Role $copy.Version $copy.Length $copy.Hash
        $first=$receipts[$i]
        if($rechecked.copy_scope_id -cne $first.copy_scope_id -or $rechecked.verify_status -ne $first.verify_status -or
           $rechecked.close_status -ne $first.close_status -or $rechecked.disposition -cne $first.disposition -or
           $rechecked.secondary_signatures -ne $first.secondary_signatures){throw 'Qualification copy identity or native observation changed; preserve fixture.'}
    }
    foreach($receipt in $receipts){Write-Output ($receipt|ConvertTo-Json -Depth 4 -Compress)}
    Write-Output 'PASS actual offline unsigned Authenticode observations on exact byte-identical release copies; original bytes unchanged, no publisher or release authorization.'
    $verified=$true
}finally{
    if($null -ne $nativeSetupStream){$nativeSetupStream.Dispose()}
    if($null -ne $setupStream){$setupStream.Dispose()}
    if($null -ne $managerStream){$managerStream.Dispose()}
    # A failed observation is preserved. On success remove only our two exact
    # bounded ordinary leaves, not arbitrary/recursive fixture contents.
    if($verified){
        $actual=Ordinary-Directory $work
        $items=@(Get-ChildItem -LiteralPath $actual.FullName -Force)
        if($items.Count -ne 2){throw 'Unexpected qualification fixture contents; refuse cleanup.'}
        foreach($copy in $copies){
            $item=Get-Item -LiteralPath $copy.Path
            if($item.PSIsContainer -or $item.Directory.FullName -ine $work -or
               ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0 -or $item.Length -ne $copy.Length -or
               (Get-FileHash -LiteralPath $item.FullName -Algorithm SHA256).Hash.ToLowerInvariant() -cne $copy.Hash){throw 'Qualification copy changed; refuse cleanup.'}
        }
        foreach($copy in $copies){Remove-Item -LiteralPath $copy.Path}
        [IO.Directory]::Delete($work,$false)
    }
}
