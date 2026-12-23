# Recompute the synthetic examples independently of any renderer or telemetry provider.
# From the repository root: pwsh -NoProfile -File tests/fixtures/qa/verify-frametime-oracles.ps1
$ErrorActionPreference = 'Stop'
$fixture = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'frametime-oracles.json') | ConvertFrom-Json
if ($fixture.kind -ne 'synthetic_math_oracle_not_benchmark' -or $fixture.cases.Count -ne 2) { throw 'Unexpected fixture' }
foreach ($case in $fixture.cases) {
    $xs = @($case.interval_runs | ForEach-Object {
        if ($_.ms -le 0 -or $_.count -lt 1 -or $_.count -gt 10000) { throw 'Invalid fixture interval' }
        for ($i = 0; $i -lt $_.count; $i++) { [double]$_.ms }
    } | Sort-Object)
    $n = $xs.Count
    $total = ($xs | Measure-Object -Sum).Sum
    $tail = ($xs | Select-Object -Last ([int][Math]::Ceiling($n * 0.01)) | Measure-Object -Average).Average
    $v = @{
        n = $n; duration_ms = $total; fps = $n * 1000 / $total
        median_ms = ($xs[[int][Math]::Floor(($n-1)/2)] + $xs[[int][Math]::Floor($n/2)]) / 2
        p95_ms = $xs[[int][Math]::Ceiling($n * 0.95)-1]; p99_ms = $xs[[int][Math]::Ceiling($n * 0.99)-1]
        low_1pct_fps = 1000 / $tail; worst_ms = $xs[-1]
        over_33_ms = @($xs | Where-Object { $_ -gt 33 }).Count; over_50_ms = @($xs | Where-Object { $_ -gt 50 }).Count
    }
    if ($case.expected.PSObject.Properties.Name.Count -ne $v.Count) { throw 'Missing expected metric' }
    foreach ($key in $v.Keys) {
        $expected = $case.expected.PSObject.Properties[$key]
        if ($null -eq $expected -or [Math]::Abs($v[$key] - $expected.Value) -gt 1e-8) {
            throw "$($case.name): $key was $($v[$key]), expected $($case.expected.$key)"
        }
    }
    Write-Output "PASS $($case.name) (synthetic arithmetic only)"
}
