# Contract negatives for Cargo JSON event provenance and the actual DXBC gate.
# No fabricated positive shader bytes: the native release builds prove those.
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'native-sdk-tools.ps1')
function Assert-Throws([scriptblock]$Action,[string]$Expected) {
    try { & $Action | Out-Null } catch {
        if($_.Exception.Message -like "*$Expected*"){return}
        throw
    }
    throw "Expected refusal: $Expected"
}
$root=Join-Path ([IO.Path]::GetTempPath()) "gge-cargo-output-contract-$([guid]::NewGuid().ToString('N'))"
$release=Join-Path $root 'x86_64-pc-windows-msvc/release'
$modern=Join-Path $release 'build/gpui_renderer_d3d11/0123456789abcdef/out'
$old=Join-Path $release 'build/gpui_renderer_d3d11-0123456789abcdef/out'
$debug=Join-Path $root 'x86_64-pc-windows-msvc/debug/build/gpui_renderer_d3d11/0123456789abcdef/out'
$wrong=Join-Path $release 'build/gpui_renderer_d3d11/0123456789abcdef/other/out'
$other=Join-Path $release 'build/other/0123456789abcdef/out'
try {
    foreach($dir in @($modern,$old,$debug,$wrong,$other)){[IO.Directory]::CreateDirectory($dir)|Out-Null}
    $event=@{reason='build-script-executed';package_id=$script:GgeRendererPackageId;out_dir=$modern}
    $selected=Get-GgeRendererEventOutDirectory $event
    if($selected -cne $modern -or (Resolve-GgeRendererOutDirectory $release $selected).Relative -cne 'build/gpui_renderer_d3d11/0123456789abcdef/out'){throw 'Exact Cargo v2 path was not admitted.'}
    $event.out_dir=$old
    if((Resolve-GgeRendererOutDirectory $release (Get-GgeRendererEventOutDirectory $event)).Relative -cne 'build/gpui_renderer_d3d11-0123456789abcdef/out'){throw 'Exact legacy event path was not admitted.'}
    $event.package_id='registry+https://github.com/rust-lang/crates.io-index#gpui_renderer_d3d11@0.3.1'
    if($null -ne (Get-GgeRendererEventOutDirectory $event)){throw 'Unexpected renderer version admitted.'}
    $event.package_id=$script:GgeRendererPackageId
    $event.out_dir=42
    Assert-Throws {Get-GgeRendererEventOutDirectory $event} 'Invalid pinned renderer'
    foreach($bad in @($debug,$wrong,$other,(Join-Path $release 'build/gpui_renderer_d3d11/bad/out'),(Join-Path $modern '../out'))){
        $event.out_dir=$bad
        Assert-Throws {Resolve-GgeRendererOutDirectory $release (Get-GgeRendererEventOutDirectory $event)} 'Renderer'
    }
    Assert-Throws {Assert-GgeRendererObjects $release @($modern)} 'Incomplete or unexpected'
    $expected=@('quad','opaque_quad','shadow','path_tile','underline','monochrome_sprite','subpixel_sprite','polychrome_sprite' | ForEach-Object {"${_}_vs.cso"; "${_}_ps.cso"})
    foreach($file in $expected){[IO.File]::WriteAllBytes((Join-Path $modern $file),[byte[]]@())}
    Assert-Throws {Assert-GgeRendererObjects $release @($modern)} 'Invalid bounded'
    foreach($file in $expected){[IO.File]::WriteAllBytes((Join-Path $modern $file),[byte[]]::new(64))}
    Assert-Throws {Assert-GgeRendererObjects $release @($modern)} 'Not actual DXBC'
    [IO.File]::WriteAllBytes((Join-Path $modern 'unexpected.cso'),[byte[]]::new(64))
    Assert-Throws {Assert-GgeRendererObjects $release @($modern)} 'Incomplete or unexpected'
    Write-Host 'PASS renderer Cargo event source/path and missing/placeholder/malformed shader refusal contracts (no fabricated positive DXBC).'
} finally {
    if(Test-Path -LiteralPath $root){Remove-Item -LiteralPath $root -Recurse -Force}
}
