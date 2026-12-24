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
function Assert-GgeRendererObjects {
    param([Parameter(Mandatory)][string]$ReleaseDirectory)
    # The pinned gpui_renderer_d3d11 builds these 16 real HLSL programs via SDK FXC.
    # Reject the empty debug cross-target placeholders and unknown/missing objects.
    $expected = @('quad','opaque_quad','shadow','path_tile','underline','monochrome_sprite','subpixel_sprite','polychrome_sprite' | ForEach-Object { "${_}_vs.cso"; "${_}_ps.cso" }) | Sort-Object -CaseSensitive
    $dirs = @(Get-ChildItem -LiteralPath (Join-Path $ReleaseDirectory 'build') -Directory -Filter 'gpui_renderer_d3d11-*' | ForEach-Object {
        $out = Join-Path $_.FullName 'out'
        if (Test-Path -LiteralPath $out -PathType Container) { Get-Item -LiteralPath $out }
    })
    if ($dirs.Count -eq 0) { throw 'Missing actual native GPUI renderer shader build output.' }
    foreach ($dir in $dirs) {
        if (($dir.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw 'Unexpected GPUI shader output directory.' }
        $files = @(Get-ChildItem -LiteralPath $dir.FullName -Filter '*.cso' -File | Sort-Object Name -CaseSensitive)
        if ($files.Count -ne $expected.Count -or ($files.Name -join '|') -cne ($expected -join '|')) { throw 'Incomplete or unexpected GPUI D3D11 renderer shader objects.' }
        foreach ($file in $files) {
            if ($file.Length -le 32 -or $file.Length -gt 16MB -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw "Invalid bounded GPUI shader object: $($file.Name)" }
            $stream = [IO.File]::OpenRead($file.FullName)
            try {
                $reader = [IO.BinaryReader]::new($stream)
                if ($reader.ReadUInt32() -ne 0x43425844) { throw "Not actual DXBC: $($file.Name)" }
            } finally { $stream.Dispose() }
        }
    }
    Write-Output "PASS actual release GPUI D3D11 FXC outputs: sets=$($dirs.Count) shadersPerSet=$($expected.Count) DXBC=true"
}
