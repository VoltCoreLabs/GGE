# The active desktop package graph must remain pure native Rust/GPUI/Windows.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '..')).FullName
Push-Location -LiteralPath $root
try {
    $tracked = @(& git ls-files -- . ":!docs/**")
    if ($LASTEXITCODE -ne 0) { throw 'Unable to inspect tracked application source paths.' }
    if (!$tracked.Count) { throw 'Missing active tracked source.' }
    $legacy = @($tracked | Where-Object { $_ -match '(?i)(^|/)(src-tauri|node_modules|dist|nsis)(/|$)|(^|/)(package\.json|bun\.lockb?|package-lock\.json|yarn\.lock|pnpm-lock\.yaml|tsconfig[^/]*\.json|vite\.config[^/]*)$|\.(tsx?|jsx?|mjs|cjs|html|css|nsi)$' })
    if ($legacy.Count) { throw "Retired frontend/runtime artifacts remain in active source: $($legacy -join ', ')" }
    $forbidden = '(?i)^(tauri(?:[-_].*)?|wry(?:[-_].*)?|webview(?:[-_0-9].*)?|webkit2gtk(?:[-_].*)?|bun(?:[-_].*)?)$'
    $lock = Get-Content -Raw -LiteralPath 'Cargo.lock'
    foreach ($m in [regex]::Matches($lock,'(?m)^name = "([^"]+)"\r?$')) {
        if ($m.Groups[1].Value -match $forbidden) { throw "Forbidden legacy runtime dependency in lock: $($m.Groups[1].Value)" }
    }
    $raw = & cargo metadata --locked --format-version 1 --filter-platform x86_64-pc-windows-msvc --features gge-setup/native-ui
    if ($LASTEXITCODE -ne 0) { throw 'Locked native Windows dependency resolution failed.' }
    $metadata = $raw | ConvertFrom-Json
    foreach ($name in @('gge-manager','gge-setup','gpui','gpui_platform_windows','gpui_renderer_d3d11')) {
        $packages = @($metadata.packages | Where-Object name -CEQ $name)
        if ($packages.Count -ne 1) { throw "Missing or ambiguous native package $name." }
        if ($name.StartsWith('gpui') -and $packages[0].version -cne '0.3.0') { throw "Unexpected GPUI package version for $name." }
    }
    $platform = $metadata.packages | Where-Object name -CEQ 'gpui_platform_windows'
    $renderer = $metadata.resolve.nodes | Where-Object id -CEQ $platform.id
    if ($renderer.features.Count -ne 1 -or $renderer.features[0] -cne 'd3d11') { throw 'The direct official Windows backend must enable precisely d3d11.' }
    foreach ($appName in @('gge-manager','gge-setup')) {
        $app = $metadata.packages | Where-Object name -CEQ $appName
        $dep = @($app.dependencies | Where-Object name -CEQ 'gpui_platform_windows')
        if ($dep.Count -ne 1 -or $dep[0].uses_default_features -or $dep[0].features.Count -ne 1 -or $dep[0].features[0] -cne 'd3d11') { throw "$appName must explicitly select official D3D11 window rendering without default features." }
    }
    $ids = @($metadata.resolve.nodes | ForEach-Object id)
    foreach ($pkg in $metadata.packages) {
        if ($ids -contains $pkg.id -and ($pkg.name -match $forbidden -or $pkg.name -ceq 'gpui_platform')) { throw "Forbidden alternate desktop runtime in resolved graph: $($pkg.name)" }
    }
    Write-Output 'PASS locked native Manager + Setup: GPUI 0.3.0 direct Windows D3D11 backend, no retired frontend/runtime packages or active source artifacts.'
} finally { Pop-Location }
