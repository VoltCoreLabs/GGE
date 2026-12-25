# Official Windows SDK tools for our local/native hosted build. No tool downloads.
function Get-GgeSdkTool {
    param([Parameter(Mandatory)][ValidateSet('fxc.exe','mt.exe')][string]$Name)
    if (![OperatingSystem]::IsWindows()) { throw 'Windows SDK tools require a Windows build host.' }
    $sdk = Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Windows Kits/10/bin'
    $tools = @(Get-ChildItem -LiteralPath $sdk -Directory | Where-Object { $_.Name -match '^10\.[0-9]+\.[0-9]+\.[0-9]+$' -and ($_.Attributes -band [IO.FileAttributes]::ReparsePoint) -eq 0 } |
        Sort-Object { [version]$_.Name } -Descending | ForEach-Object {
            $candidate = Join-Path $_.FullName "x64/$Name"
            if (Test-Path -LiteralPath $candidate -PathType Leaf) { Get-Item -LiteralPath $candidate }
        })
    if ($tools.Count -eq 0 -or ($tools[0].Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw "A genuine Windows SDK x64 $Name is required." }
    return $tools[0]
}
# Actual Cargo1.100 build-script-executed events, not a filesystem scan of
# build outputs (Cargo v2 also puts library metadata in package/hash/out).
$script:GgeRendererPackageId = 'registry+https://github.com/rust-lang/crates.io-index#gpui_renderer_d3d11@0.3.0'
function Resolve-GgeRendererOutDirectory {
    param([Parameter(Mandatory)][string]$ReleaseDirectory,[Parameter(Mandatory)][string]$OutDirectory)
    if (![IO.Path]::IsPathFullyQualified($ReleaseDirectory) -or ![IO.Path]::IsPathFullyQualified($OutDirectory) -or
        $OutDirectory -match '(?:^|[\\/])\.\.?(?:[\\/]|$)') { throw 'Renderer event must name an exact absolute owned release output.' }
    $release = Get-Item -LiteralPath $ReleaseDirectory
    if (!$release.PSIsContainer -or $release.Name -cne 'release' -or $release.Parent.Name -cne 'x86_64-pc-windows-msvc' -or
        ($release.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0 -or
        ($release.Parent.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw 'Expected exact ordinary x64 MSVC release root.' }
    for($ancestor=$release.Parent.Parent; $null -ne $ancestor; $ancestor=$ancestor.Parent){
        if(($ancestor.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Renderer release root ancestry contains a reparse point.'}
    }
    $full = [IO.Path]::GetFullPath($OutDirectory)
    $relative = [IO.Path]::GetRelativePath($release.FullName,$full).Replace('\','/')
    # Legacy and Cargo1.100 nested layouts are accepted only when named by the
    # actual event. No scan, debug/host output, arbitrary recursion, or unrelated units.
    if ($relative -cnotmatch '^build/gpui_renderer_d3d11(?:/|-)[0-9a-f]{16}/out$') {
        throw 'Renderer build-script event is not a pinned x64 release renderer output.'
    }
    $current=$release.FullName
    foreach($part in $relative.Split('/')){
        $current=Join-Path $current $part
        $item=Get-Item -LiteralPath $current
        if(!$item.PSIsContainer -or $item.Name -cne $part -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){
            throw 'Unexpected renderer event output component.'
        }
    }
    return [pscustomobject]@{FullName=$full; Relative=$relative}
}
function Get-GgeRendererEventOutDirectory {
    param([Parameter(Mandatory)]$Event)
    if($Event.reason -cne 'build-script-executed' -or $Event.package_id -cne $script:GgeRendererPackageId){return}
    if(!($Event.out_dir -is [string]) -or [string]::IsNullOrWhiteSpace($Event.out_dir)){throw 'Invalid pinned renderer build-script event.'}
    return $Event.out_dir
}
function Assert-GgeRendererObjects {
    param([Parameter(Mandatory)][string]$ReleaseDirectory,[Parameter(Mandatory)][string[]]$OutDirectories)
    # Pinned renderer builds these 16 HLSL programs via SDK FXC.
    $expected = @('quad','opaque_quad','shadow','path_tile','underline','monochrome_sprite','subpixel_sprite','polychrome_sprite' | ForEach-Object { "${_}_vs.cso"; "${_}_ps.cso" }) | Sort-Object -CaseSensitive
    if($OutDirectories.Count -eq 0 -or $OutDirectories.Count -gt 16){throw 'Missing or excessive actual release renderer build-script events.'}
    $seen=[Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    $sets=@()
    foreach($out in $OutDirectories){
        $dir=Resolve-GgeRendererOutDirectory -ReleaseDirectory $ReleaseDirectory -OutDirectory $out
        if(!$seen.Add($dir.Relative)){throw 'Duplicate renderer build-script output set.'}
        $files=@(Get-ChildItem -LiteralPath $dir.FullName -Filter '*.cso' -File -Force | Sort-Object Name -CaseSensitive)
        if($files.Count -ne $expected.Count -or ($files.Name -join '|') -cne ($expected -join '|')){throw 'Incomplete or unexpected GPUI D3D11 renderer shader objects.'}
        $digests=@()
        foreach($file in $files){
            if($file.Length -le 32 -or $file.Length -gt 16MB -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw "Invalid bounded GPUI shader object: $($file.Name)"}
            $stream=[IO.File]::OpenRead($file.FullName)
            try{
                $reader=[IO.BinaryReader]::new($stream)
                if($stream.Length -ne $file.Length -or $reader.ReadUInt32() -ne 0x43425844){throw "Not actual DXBC: $($file.Name)"}
                # DXBC container's declared length must agree with the exact bounded file.
                $stream.Position=24
                if($reader.ReadUInt32() -ne $stream.Length){throw "Invalid DXBC declared size: $($file.Name)"}
                $stream.Position=0
                $hash=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream)).ToLowerInvariant()
                $digests += "$($file.Name)=$hash"
            } finally {$stream.Dispose()}
        }
        $setHash=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::ASCII.GetBytes(($digests -join '|')))).ToLowerInvariant()
        $sets += [pscustomobject]@{path=$dir.Relative;sha256=$setHash}
        Write-Host "PASS renderer OUT_DIR: $($dir.Relative) shaderSetSha256=$setHash"
    }
    Write-Host "PASS actual release GPUI D3D11 FXC outputs: sets=$($sets.Count) shadersPerSet=$($expected.Count) DXBC=true"
    return @($sets | Sort-Object path -CaseSensitive)
}
function Invoke-GgeNativeReleaseBuild {
    param(
        [Parameter(Mandatory)][ValidateSet('gge-manager','gge-setup')][string]$Package,
        [Parameter(Mandatory)][string]$TargetDirectory,
        [Parameter(Mandatory)]$Fxc,
        [switch]$BundleManager,
        [switch]$BundleLegacyRelease
    )
    if(![OperatingSystem]::IsWindows() -or (Test-Path Env:GPUI_SHADERS_DIR) -or
       $env:GPUI_FXC_PATH -ine $Fxc.FullName){throw 'A genuine native release with the exact selected SDK FXC and no shader override is required.'}
    if(($BundleManager -and $BundleLegacyRelease) -or
       (($BundleManager.IsPresent -or $BundleLegacyRelease.IsPresent) -ne ($Package -ceq 'gge-setup'))){
        throw 'Exactly one explicit Setup bundle flavor is required for Setup and none for Manager.'
    }
    $target=[IO.Path]::GetFullPath($TargetDirectory)
    $release=Join-Path $target 'x86_64-pc-windows-msvc/release'
    $expectedExe=Join-Path $release "$Package.exe"
    $fxcHash=(Get-FileHash -LiteralPath $Fxc.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    $buildArgs=@('build','--locked','--release','-p',$Package,'--target','x86_64-pc-windows-msvc','--target-dir',$target,'--message-format=json-render-diagnostics')
    if($BundleManager){$buildArgs+=@('--bin','gge-setup','--features','bundle-manager')}
    elseif($BundleLegacyRelease){$buildArgs+=@('--bin','gge-setup','--features','bundle-legacy-release')}
    $dirs=[Collections.Generic.List[string]]::new()
    $artifacts=[Collections.Generic.List[string]]::new()
    # Cargo documents JSON build-script-executed.out_dir (including fresh build
    # units), and compiler-artifact.executable. Keep stderr/progress and rendered
    # diagnostics visible; do not infer a renderer from cargo's internal layout.
    & cargo @buildArgs | ForEach-Object {
        $event=ConvertFrom-Json -InputObject $_ -AsHashtable -Depth 64
        if($event.reason -ceq 'compiler-message'){
            if($event.message.rendered){[Console]::Write([string]$event.message.rendered)}
        } elseif($event.reason -ceq 'build-script-executed'){
            $out=Get-GgeRendererEventOutDirectory $event
            if($null -ne $out -and !$dirs.Contains($out)){$dirs.Add($out)}
        } elseif($event.reason -ceq 'compiler-artifact' -and $event.target.name -ceq $Package -and @($event.target.kind) -ccontains 'bin' -and $null -ne $event.executable){
            if(!($event.executable -is [string]) -or ![IO.Path]::IsPathFullyQualified($event.executable) -or [IO.Path]::GetFullPath($event.executable) -ine [IO.Path]::GetFullPath($expectedExe)){throw 'Unexpected native compiler-artifact executable path.'}
            if(!$artifacts.Contains($event.executable)){$artifacts.Add($event.executable)}
        }
    }
    if($LASTEXITCODE -ne 0){throw "Native $Package release build failed."}
    if($dirs.Count -eq 0 -or $artifacts.Count -ne 1){throw "Missing exact renderer/EXE Cargo release event for $Package."}
    $sets=@(Assert-GgeRendererObjects -ReleaseDirectory $release -OutDirectories $dirs.ToArray())
    $binary=Get-Item -LiteralPath $expectedExe
    if($binary.PSIsContainer -or $binary.Name -cne "$Package.exe" -or $binary.Length -le 0 -or $binary.Length -gt 1GB -or
       ($binary.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0 -or (Get-FileHash -LiteralPath $Fxc.FullName -Algorithm SHA256).Hash.ToLowerInvariant() -cne $fxcHash){throw 'Native artifact or selected FXC changed/refused.'}
    $hash=(Get-FileHash -LiteralPath $binary.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    return [pscustomobject]@{schema_version=1;package=$Package;executable_sha256=$hash;fxc_sha256=$fxcHash;renderer_package_id=$script:GgeRendererPackageId;sets=$sets}
}
function Confirm-GgeNativeReleaseEvidence {
    param([Parameter(Mandatory)]$Receipt,[Parameter(Mandatory)][string]$Package,[Parameter(Mandatory)][string]$ReleaseDirectory,[Parameter(Mandatory)]$Fxc)
    if(($Receipt.PSObject.Properties.Name | Sort-Object -CaseSensitive) -join '|' -cne 'executable_sha256|fxc_sha256|package|renderer_package_id|schema_version|sets' -or
       $Receipt.schema_version -ne 1 -or $Receipt.package -cne $Package -or $Receipt.renderer_package_id -cne $script:GgeRendererPackageId -or
       $Receipt.executable_sha256 -cnotmatch '^[0-9a-f]{64}$' -or $Receipt.fxc_sha256 -cnotmatch '^[0-9a-f]{64}$' -or
       (Get-FileHash -LiteralPath $Fxc.FullName -Algorithm SHA256).Hash.ToLowerInvariant() -cne $Receipt.fxc_sha256){throw 'Native release event receipt or SDK identity mismatch.'}
    $binary=Get-Item -LiteralPath (Join-Path $ReleaseDirectory "$Package.exe")
    if($binary.PSIsContainer -or $binary.Name -cne "$Package.exe" -or ($binary.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0 -or $binary.Length -le 0 -or $binary.Length -gt 1GB -or
       (Get-FileHash -LiteralPath $binary.FullName -Algorithm SHA256).Hash.ToLowerInvariant() -cne $Receipt.executable_sha256){throw 'Exact native release binary no longer matches its Cargo event receipt.'}
    $previous=@($Receipt.sets)
    if($previous.Count -eq 0 -or $previous.Count -gt 16){throw 'Missing bounded renderer event sets.'}
    $outDirs=@()
    foreach($set in $previous){
        if(($set.PSObject.Properties.Name | Sort-Object -CaseSensitive) -join '|' -cne 'path|sha256' -or
           !($set.path -is [string]) -or $set.path -cnotmatch '^build/gpui_renderer_d3d11(?:/|-)[0-9a-f]{16}/out$' -or
           $set.sha256 -cnotmatch '^[0-9a-f]{64}$'){throw 'Invalid exact renderer event set receipt.'}
        $outDirs+=Join-Path $ReleaseDirectory $set.path
    }
    $actual=@(Assert-GgeRendererObjects -ReleaseDirectory $ReleaseDirectory -OutDirectories $outDirs)
    if($actual.Count -ne $previous.Count){throw 'Renderer event set count changed.'}
    for($i=0;$i -lt $actual.Count;$i++){
        if($actual[$i].path -cne $previous[$i].path -or $actual[$i].sha256 -cne $previous[$i].sha256){throw 'Actual renderer shader output changed after Cargo event.'}
    }
    Write-Host "PASS exact release event receipt: package=$Package executableSha256=$($Receipt.executable_sha256) fxcSha256=$($Receipt.fxc_sha256)"
}
function Get-GgeManagerEvidencePath([string]$ReleaseDirectory,[string]$Hash){
    if($Hash -cnotmatch '^[0-9a-f]{64}$'){throw 'Invalid Manager evidence SHA.'}
    Join-Path $ReleaseDirectory "gge-manager.$Hash.gpui-build.json"
}
function Write-GgeManagerEvidence($Receipt,[string]$ReleaseDirectory,$Fxc){
    Confirm-GgeNativeReleaseEvidence -Receipt $Receipt -Package 'gge-manager' -ReleaseDirectory $ReleaseDirectory -Fxc $Fxc
    $path=Get-GgeManagerEvidencePath $ReleaseDirectory $Receipt.executable_sha256
    $bytes=[Text.Encoding]::UTF8.GetBytes(($Receipt|ConvertTo-Json -Compress -Depth 8))
    if($bytes.Length -le 0 -or $bytes.Length -gt 64KB){throw 'Invalid bounded Manager build receipt size.'}
    if(!(Test-Path -LiteralPath $path)){
        $stream=[IO.File]::Open($path,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
        try{$stream.Write($bytes,0,$bytes.Length);$stream.Flush($true)}finally{$stream.Dispose()}
    }
    $item=Get-Item -LiteralPath $path
    if($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0 -or $item.Length -ne $bytes.Length -or
       [Convert]::ToBase64String([IO.File]::ReadAllBytes($item.FullName)) -cne [Convert]::ToBase64String($bytes)){
        throw 'Existing Manager build receipt differs; refuse overwrite of unexplained output.'
    }
}
function Read-GgeManagerEvidence([string]$ReleaseDirectory,[string]$Hash,$Fxc){
    $path=Get-GgeManagerEvidencePath $ReleaseDirectory $Hash
    $item=Get-Item -LiteralPath $path
    if($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0 -or $item.Length -le 0 -or $item.Length -gt 64KB){throw 'Missing exact ordinary Manager build event receipt.'}
    $receipt=ConvertFrom-Json -InputObject ([IO.File]::ReadAllText($item.FullName)) -Depth 8
    if($receipt.executable_sha256 -cne $Hash){throw 'Manager event receipt mismatch.'}
    Confirm-GgeNativeReleaseEvidence -Receipt $receipt -Package 'gge-manager' -ReleaseDirectory $ReleaseDirectory -Fxc $Fxc
    return $receipt
}
