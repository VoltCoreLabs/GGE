[CmdletBinding()]
param([Parameter(Mandatory)][ValidateSet('Preflight','Capture')][string]$Mode)

# Only the explicit hosted Windows workflow may use this orchestrator.
# All paths below are derived from the exact checkout or a fresh runner-owned
# temporary tree. Native output is bounded and not copied into public evidence.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$Utf8 = [Text.UTF8Encoding]::new($false, $true)
$RepoName = 'VoltCoreLabs/GGE'
$InputMembers = [ordered]@{
    'gge-test-harness.exe' = 16777216L
    'bundle/manifest.json' = 16384L
    'bundle/cloud_temporal_march_cs.dxbc' = 1048576L
    'bundle/cloud_temporal_resolve_cs.dxbc' = 1048576L
    'README.md' = 2097152L
}
$Reports = [ordered]@{
    'manifest.json' = 16384L
    'capture.csv' = 16384L
    'frames.csv' = 2097152L
    'gpu-queries.csv' = 2097152L
    'complete.txt' = 4096L
}
$VideoName = 'cloud-light-cycle.avi'
$VideoLimit = 943761832L # exact worst admitted MPNG packet/index size
$StageLimit = 948074920L
$CaptureLimit = 2009632768L # full raw + bounded PNG + all five reports, private
$InputZipLimit = 16777216L
function Refuse([string]$Code) { throw "p061:$Code" }

function PlainDirectory([string]$Path) {
    if ($Path -cnotmatch '^[A-Za-z]:[\\/]' -or $Path -match '[\r\n]') { Refuse 'directory_path' }
    $item = Get-Item -LiteralPath ([IO.Path]::GetFullPath($Path)) -Force
    if ($item -isnot [IO.DirectoryInfo]) { Refuse 'directory_kind' }
    $at = $item
    while ($null -ne $at) {
        if (($at.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { Refuse 'directory_reparse' }
        $at = $at.Parent
    }
    if ([IO.DriveInfo]::new($item.Root.Name).DriveType -ne [IO.DriveType]::Fixed) { Refuse 'directory_drive' }
    return $item
}
function PlainFile([string]$Path, [long]$Limit) {
    [void](PlainDirectory ([IO.Path]::GetDirectoryName([IO.Path]::GetFullPath($Path))))
    $item = Get-Item -LiteralPath ([IO.Path]::GetFullPath($Path)) -Force
    if ($item -isnot [IO.FileInfo] -or $item.Length -le 0 -or $item.Length -gt $Limit -or
        ($item.Attributes -band ([IO.FileAttributes]::ReparsePoint -bor [IO.FileAttributes]::Hidden)) -ne 0) {
        Refuse 'file_kind_or_bound'
    }
    return $item
}
function NewPlainDirectory([string]$Parent, [string]$Leaf) {
    [void](PlainDirectory $Parent)
    if ($Leaf -cnotmatch '^[a-z0-9][a-z0-9-]{0,80}$') { Refuse 'new_directory_name' }
    $path = Join-Path $Parent $Leaf
    if (Test-Path -LiteralPath $path) { Refuse 'new_directory_exists' }
    [void](New-Item -ItemType Directory -Path $path)
    return (PlainDirectory $path).FullName
}
function AssertNames([string]$Directory, [string[]]$Names) {
    [void](PlainDirectory $Directory)
    $set = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($n in $Names) { if (!$set.Add($n)) { Refuse 'duplicate_expected_name' } }
    $items = @(Get-ChildItem -LiteralPath $Directory -Force)
    if ($items.Count -ne $Names.Count) { Refuse 'inventory_count' }
    foreach ($item in $items) {
        if (!$set.Remove($item.Name)) { Refuse 'inventory_name' }
        if (($item.Attributes -band ([IO.FileAttributes]::ReparsePoint -bor [IO.FileAttributes]::Hidden)) -ne 0) {
            Refuse 'inventory_attributes'
        }
    }
    if ($set.Count -ne 0) { Refuse 'inventory_missing' }
}
function Sha([string]$Path, [long]$Limit) {
    $file = PlainFile $Path $Limit
    return (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
}
function ReadText([string]$Path, [long]$Limit) {
    $file = PlainFile $Path $Limit
    $stream = [IO.File]::Open($file.FullName, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    try {
        if ($stream.Length -le 0 -or $stream.Length -gt $Limit) { Refuse 'text_bound' }
        $bytes = [byte[]]::new([int]$stream.Length)
        $stream.ReadExactly($bytes, 0, $bytes.Length)
        if ($stream.ReadByte() -ne -1) { Refuse 'text_grew' }
        return $Utf8.GetString($bytes)
    } finally { $stream.Dispose() }
}
function WriteNewText([string]$Path, [string]$Text, [int]$Limit) {
    [void](PlainDirectory ([IO.Path]::GetDirectoryName($Path)))
    $bytes = $Utf8.GetBytes($Text)
    if ($bytes.Length -le 0 -or $bytes.Length -gt $Limit) { Refuse 'output_text_bound' }
    $stream = [IO.File]::Open($Path, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
    try { $stream.Write($bytes, 0, $bytes.Length); $stream.Flush($true) }
    finally { $stream.Dispose() }
}
function CopyNew([string]$Source, [string]$Destination, [long]$Limit) {
    $file = PlainFile $Source $Limit
    $before = Sha $file.FullName $Limit
    [void](PlainDirectory ([IO.Path]::GetDirectoryName($Destination)))
    [IO.File]::Copy($file.FullName, $Destination, $false)
    if ((Sha $Destination $Limit) -cne $before -or (Sha $file.FullName $Limit) -cne $before) { Refuse 'copy_mismatch' }
    return $before
}
function Output([string]$Name, [string]$Value) {
    if ($Value -match '[\r\n]' -or $Name -cnotmatch '^[a-z_]+$') { Refuse 'workflow_output' }
    "$Name=$Value" | Out-File -LiteralPath $env:GITHUB_OUTPUT -Encoding utf8 -Append
}
function GitOne([string[]]$GitArgs) {
    $rows = @(& git.exe -C $Repo @GitArgs 2>$null)
    if ($LASTEXITCODE -ne 0 -or $rows.Count -ne 1) { Refuse 'git_identity' }
    return $rows[0].Trim()
}
function CheckSource {
    if ((GitOne @('rev-parse','HEAD')) -cne $env:GITHUB_SHA) { Refuse 'source_mismatch' }
    & git.exe -C $Repo diff --quiet HEAD -- 2>$null
    if ($LASTEXITCODE -ne 0) { Refuse 'source_tracked_changes' }
}
function Api([string]$Path) {
    # Only the fixed GitHub REST origin and closed endpoint suffixes constructed
    # below; bearer is present in the preflight step only, not the native run.
    if (!$env:GH_TOKEN -or $Path -cnotmatch '^/(git/ref/heads/main|actions/workflows/check\.yml|actions/runs/[1-9][0-9]*(?:/jobs\?per_page=100|/artifacts\?per_page=100)?)$') {
        Refuse 'api_scope'
    }
    $headers = @{ Authorization = "Bearer $env:GH_TOKEN"; Accept = 'application/vnd.github+json'; 'X-GitHub-Api-Version' = '2022-11-28' }
    return Invoke-RestMethod -Method Get -Uri ("https://api.github.com/repos/$RepoName" + $Path) -Headers $headers -TimeoutSec 30 -MaximumRedirection 0
}

function Preflight {
    $live = Api '/git/ref/heads/main'
    if ($live.object.sha -cne $env:GITHUB_SHA) { Refuse 'not_live_main_at_preflight' }
    $ordinary = Api '/actions/workflows/check.yml'
    $run = Api "/actions/runs/$RunId"
    if ([string]$run.id -cne $RunId -or $run.name -cne 'Workspace' -or
        $run.path -cne '.github/workflows/check.yml' -or $run.workflow_id -ne $ordinary.id -or
        $run.event -cne 'push' -or $run.head_branch -cne 'main' -or $run.head_sha -cne $env:GITHUB_SHA -or
        $run.repository.full_name -cne $RepoName -or $run.head_repository.full_name -cne $RepoName -or
        $run.run_attempt -ne 1 -or $run.status -cne 'completed' -or $run.conclusion -cne 'success') {
        Refuse 'ordinary_run_not_exact_success'
    }
    $jobs = Api "/actions/runs/$RunId/jobs?per_page=100"
    if ($jobs.total_count -ne 1 -or @($jobs.jobs).Count -ne 1) { Refuse 'ordinary_job_count' }
    $job = $jobs.jobs[0]
    if ($job.name -cne 'Rust / windows-latest' -or $job.status -cne 'completed' -or
        $job.conclusion -cne 'success' -or @($job.steps | Where-Object {
            $_.status -cne 'completed' -or $_.conclusion -cne 'success'
        }).Count -ne 0) { Refuse 'ordinary_steps_not_full_success' }
    foreach ($name in @(
        'Run cargo test --locked --workspace --all-targets --features gge-setup/native-ui --no-fail-fast',
        'Build Windows x64 release workspace tools',
        'Verify actual Setup uninstall and user data preservation',
        'Prepare verified owned cloud preview artifact on main',
        'Upload verified owned cloud preview ZIP on main',
        'Prepare verified owned hardware qualification artifact on main',
        'Upload verified owned hardware qualification ZIP on main'
    )) {
        if (@($job.steps | Where-Object Name -CEQ $name).Count -ne 1) { Refuse 'ordinary_required_step_absent' }
    }
    $artifacts = Api "/actions/runs/$RunId/artifacts?per_page=100"
    if ($artifacts.total_count -gt 100 -or @($artifacts.artifacts).Count -ne $artifacts.total_count) { Refuse 'artifact_inventory_bound' }
    $selected = @($artifacts.artifacts | Where-Object { [string]$_.id -ceq $ArtifactId })
    if ($selected.Count -ne 1) { Refuse 'artifact_id_not_in_run' }
    $a = $selected[0]
    if ($a.name -cne "gge-owned-cloud-preview-win-x64-$env:GITHUB_SHA" -or $a.expired -ne $false -or
        ([DateTimeOffset]$a.expires_at) -le [DateTimeOffset]::UtcNow -or
        $a.digest -cne "sha256:$Digest" -or $a.size_in_bytes -lt 1 -or $a.size_in_bytes -gt $InputZipLimit) {
        Refuse 'artifact_source_digest_or_size'
    }
    CheckSource
    $root = NewPlainDirectory $Temp ('gge-p061-' + [Guid]::NewGuid().ToString('N'))
    $download = NewPlainDirectory $root 'download'
    $control = [ordered]@{
        source_commit = $env:GITHUB_SHA
        source_tree = (GitOne @('rev-parse','HEAD^{tree}'))
        lock_sha256 = (Sha (Join-Path $Repo 'Cargo.lock') 1048576)
        ordinary_workflow_sha256 = (Sha (Join-Path $Repo '.github/workflows/check.yml') 524288)
        ordinary_run_id = $RunId
        ordinary_job_id = [string]$job.id
        artifact_id = $ArtifactId
        artifact_sha256 = $Digest
        artifact_size = [long]$a.size_in_bytes
    }
    WriteNewText (Join-Path $root 'control.json') (($control | ConvertTo-Json -Depth 4 -Compress) + [char]10) 8192
    Output 'root' $root
    Output 'download' $download
    Output 'run_id' $RunId
    Output 'artifact_id' $ArtifactId
    Write-Output 'PASS exact ordinary successful main and immutable cloud artifact metadata; capture not started.'
}

function AssertPe([string]$Path) {
    $file = PlainFile $Path 16777216L
    $stream = [IO.File]::Open($file.FullName, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    try {
        $reader = [IO.BinaryReader]::new($stream)
        if ($stream.Length -lt 256 -or $reader.ReadUInt16() -ne 0x5a4d) { Refuse 'pe_dos' }
        $stream.Position = 60
        $offset = $reader.ReadUInt32()
        if ($offset -lt 64 -or $offset -gt 1048576 -or $offset + 26L -gt $stream.Length) { Refuse 'pe_offset' }
        $stream.Position = $offset
        if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne 0x8664) { Refuse 'pe_machine' }
        $stream.Position = $offset + 20
        if ($reader.ReadUInt16() -lt 2 -or ($reader.ReadUInt16() -band 0x2000) -ne 0 -or
            $reader.ReadUInt16() -ne 0x020b) { Refuse 'pe_optional_or_dll' }
    } finally { $stream.Dispose() }
    return $file
}
function ExtractInput([string]$Root, $Control) {
    $download = (PlainDirectory (Join-Path $Root 'download')).FullName
    $items = @(Get-ChildItem -LiteralPath $download -Force)
    if ($items.Count -ne 1) { Refuse 'download_inventory' }
    $zip = PlainFile $items[0].FullName $InputZipLimit
    if ($zip.Length -ne [long]$Control.artifact_size -or (Sha $zip.FullName $InputZipLimit) -cne $Digest) {
        Refuse 'download_zip_mismatch'
    }
    $inputRoot = NewPlainDirectory $Root 'input'
    $bundle = NewPlainDirectory $inputRoot 'bundle'
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $stream = [IO.File]::Open($zip.FullName, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    try {
        $archive = [IO.Compression.ZipArchive]::new($stream, [IO.Compression.ZipArchiveMode]::Read, $true)
        try {
            if ($archive.Entries.Count -ne $InputMembers.Count) { Refuse 'zip_member_count' }
            foreach ($entry in $archive.Entries) {
                $name = $entry.FullName
                if ($name -cnotin @($InputMembers.Keys) -or !$seen.Add($name)) { Refuse 'zip_member_name' }
                $limit = [long]$InputMembers[$name]
                # Refuse non-ordinary Unix modes and DOS directory/reparse/hidden bits.
                $attributes = [BitConverter]::ToUInt32([BitConverter]::GetBytes([int]$entry.ExternalAttributes), 0)
                $unixKind = ($attributes -shr 16) -band 0xf000
                if ($unixKind -notin @(0,0x8000) -or ($attributes -band 0x412) -ne 0 -or
                    $entry.Length -lt 1 -or $entry.Length -gt $limit -or
                    $entry.CompressedLength -lt 1 -or $entry.CompressedLength -gt $zip.Length) { Refuse 'zip_member_kind_or_size' }
                # Never extract an arbitrary path. The exact allowlist above binds
                # every destination to a fixed relative leaf of this new tree.
                $path = Join-Path $inputRoot $name
                $src = $entry.Open()
                try {
                    $dest = [IO.File]::Open($path, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
                    try {
                        $buffer = [byte[]]::new(65536)
                        $count = 0L
                        while (($n = $src.Read($buffer, 0, $buffer.Length)) -ne 0) {
                            $count += $n
                            if ($count -gt $entry.Length -or $count -gt $limit) { Refuse 'zip_expansion_bound' }
                            $dest.Write($buffer, 0, $n)
                        }
                        if ($count -ne $entry.Length) { Refuse 'zip_member_truncated' }
                        $dest.Flush($true)
                    } finally { $dest.Dispose() }
                } finally { $src.Dispose() }
            }
        } finally { $archive.Dispose() }
    } finally { $stream.Dispose() }
    if ((Sha $zip.FullName $InputZipLimit) -cne $Digest) { Refuse 'zip_changed' }
    AssertNames $inputRoot @('gge-test-harness.exe','README.md','bundle')
    AssertNames $bundle @('manifest.json','cloud_temporal_march_cs.dxbc','cloud_temporal_resolve_cs.dxbc')
    $hashes = [ordered]@{}
    foreach ($name in $InputMembers.Keys) { $hashes[$name] = Sha (Join-Path $inputRoot $name) $InputMembers[$name] }
    $readme = ReadText (Join-Path $inputRoot 'README.md') $InputMembers['README.md']
    $sourceMatches = [regex]::Matches($readme, '(?m)^Source commit: ([0-9a-f]{40})\r?$')
    if ($sourceMatches.Count -ne 1 -or $sourceMatches[0].Groups[1].Value -cne $env:GITHUB_SHA) { Refuse 'input_readme_source' }
    foreach ($name in @($InputMembers.Keys | Where-Object { $_ -cne 'README.md' })) {
        $hashMatches = [regex]::Matches($readme, ('(?m)^([0-9a-f]{64})  ' + [regex]::Escape($name) + '\r?$'))
        if ($hashMatches.Count -ne 1 -or $hashMatches[0].Groups[1].Value -cne $hashes[$name]) { Refuse 'input_readme_hash' }
    }
    [void](AssertPe (Join-Path $inputRoot 'gge-test-harness.exe'))
    $manifest = ReadText (Join-Path $bundle 'manifest.json') 16384 | ConvertFrom-Json -Depth 64
    if ($manifest.schema -ne 2 -or $manifest.abi -cne 'gge.d3d11.cloud-temporal-lab.v1' -or
        $null -eq $manifest.effect -or @($manifest.shaders).Count -ne 2) { Refuse 'input_manifest_layout' }
    $specs = @(
        @('cloud_temporal_march_cs','CSCloudTemporalMarch'),
        @('cloud_temporal_resolve_cs','CSCloudTemporalResolve')
    )
    for ($i=0; $i -lt 2; $i++) {
        $shader = $manifest.shaders[$i]
        $file = $specs[$i][0] + '.dxbc'
        $relative = "bundle/$file"
        $f = PlainFile (Join-Path $bundle $file) 1048576
        if ($shader.id -cne $specs[$i][0] -or $shader.entry -cne $specs[$i][1] -or
            $shader.profile -cne 'cs_5_0' -or $shader.file -cne $file -or $shader.bytes -ne $f.Length -or
            $shader.sha256 -cne $hashes[$relative]) { Refuse 'input_manifest_shader' }
        $dxbc = [IO.File]::OpenRead($f.FullName)
        try {
            $magic = [byte[]]::new(4)
            $dxbc.ReadExactly($magic, 0, 4)
            if ([Text.Encoding]::ASCII.GetString($magic) -cne 'DXBC') { Refuse 'input_dxbc_magic' }
        } finally { $dxbc.Dispose() }
    }
    # The existing native producer and verifier validate the entire fixed
    # manifest/contract and exact bytecode again, not just this inventory.
    return $hashes
}

function InvokeChild([string]$Exe, [string[]]$Arguments, [string]$Working, [int]$Seconds, [int]$MaxOut, [int]$MaxErr) {
    # Two bounded asynchronous reads avoid pipe deadlock without arbitrary
    # console output or unbounded ReadToEnd. No cmd shell or quoting synthesis.
    [void](PlainFile $Exe 536870912L)
    [void](PlainDirectory $Working)
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = $Exe
    $start.WorkingDirectory = $Working
    $start.UseShellExecute = $false
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.CreateNoWindow = $true
    foreach ($arg in $Arguments) { $start.ArgumentList.Add($arg) }
    foreach ($name in @('GH_TOKEN','GITHUB_TOKEN','ACTIONS_RUNTIME_TOKEN','ACTIONS_ID_TOKEN_REQUEST_TOKEN','ACTIONS_ID_TOKEN_REQUEST_URL',
        'GITHUB_OUTPUT','GITHUB_ENV','GITHUB_PATH','GITHUB_STEP_SUMMARY','GITHUB_STATE')) {
        [void]$start.Environment.Remove($name)
    }
    $process = [Diagnostics.Process]::new()
    $process.StartInfo = $start
    $started = $false
    $output = [IO.MemoryStream]::new()
    $errors = [IO.MemoryStream]::new()
    try {
        $started = $process.Start()
        if (!$started) { Refuse 'process_start' }
        $watch = [Diagnostics.Stopwatch]::StartNew()
        $streams = @($process.StandardOutput.BaseStream,$process.StandardError.BaseStream)
        $sinks = @($output,$errors)
        $limits = @($MaxOut,$MaxErr)
        $buffers = [object[]]::new(2)
        $tasks = [object[]]::new(2)
        $done = [bool[]]::new(2)
        for ($i=0; $i -lt 2; $i++) {
            $buffers[$i] = [byte[]]::new(8192)
            $tasks[$i] = $streams[$i].ReadAsync($buffers[$i], 0, 8192)
        }
        while (!($done[0] -and $done[1] -and $process.HasExited)) {
            if ($watch.Elapsed.TotalSeconds -ge $Seconds) { Refuse 'process_watchdog' }
            for ($i=0; $i -lt 2; $i++) {
                if (!$done[$i] -and $tasks[$i].IsCompleted) {
                    $n = $tasks[$i].GetAwaiter().GetResult()
                    if ($n -eq 0) { $done[$i] = $true; continue }
                    if ($sinks[$i].Length + $n -gt $limits[$i]) { Refuse 'process_output_bound' }
                    $sinks[$i].Write($buffers[$i], 0, $n)
                    $tasks[$i] = $streams[$i].ReadAsync($buffers[$i], 0, 8192)
                }
            }
            Start-Sleep -Milliseconds 20
        }
        if ($watch.Elapsed.TotalSeconds -ge $Seconds) { Refuse 'process_watchdog' }
        return [pscustomobject]@{
            Exit = $process.ExitCode
            Stdout = $Utf8.GetString($output.ToArray())
            Stderr = $Utf8.GetString($errors.ToArray())
        }
    } finally {
        if ($started -and !$process.HasExited) {
            # Terminate the retained exact child tree while the parent is alive.
            # The outer workflow timeout is the final bound if native teardown
            # itself fails. No later capture/upload step runs on such failure.
            try {
                $process.Kill($true)
                if (!$process.WaitForExit(10000)) { Refuse 'child_teardown_timeout' }
            } finally { $process.Dispose() }
        } else {
            # If an exited parent left descendants holding its pipes, the
            # deadline already refused the run. Only hosted job cleanup remains;
            # there is no safe post-parent tree-kill guarantee.
            $process.Dispose()
        }
        $output.Dispose()
        $errors.Dispose()
    }
}
function RequireSuccess($Result, [string]$Code) {
    if ($Result.Exit -ne 0) { Refuse $Code }
}
function BuildTools([string]$Root) {
    $toolchainHome = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path ([Environment]::GetFolderPath('UserProfile')) '.rustup' }
    $bin = (PlainDirectory (Join-Path $toolchainHome 'toolchains/1.100.1-x86_64-pc-windows-msvc/bin')).FullName
    $rustc = (PlainFile (Join-Path $bin 'rustc.exe') 536870912).FullName
    $cargo = (PlainFile (Join-Path $bin 'cargo.exe') 536870912).FullName
    if ($env:RUSTC_WRAPPER -or $env:RUSTC_WORKSPACE_WRAPPER -or $env:RUSTFLAGS -or $env:CARGO_ENCODED_RUSTFLAGS -or
        $env:CARGO_TARGET_DIR -or ($env:RUSTC -and [IO.Path]::GetFullPath($env:RUSTC) -ine $rustc)) { Refuse 'toolchain_override' }
    $r = InvokeChild $rustc @('-vV') $Repo 30 65536 65536
    RequireSuccess $r 'rustc_version'
    if ($r.Stdout -cnotmatch '(?m)^release: 1\.100\.1\r?$' -or $r.Stdout -cnotmatch '(?m)^host: x86_64-pc-windows-msvc\r?$') {
        Refuse 'rustc_pin'
    }
    $r = InvokeChild $cargo @('--version') $Repo 30 65536 65536
    RequireSuccess $r 'cargo_version'
    if ($r.Stdout -cnotmatch '^cargo 1\.100\.1(?: |[\r\n])') { Refuse 'cargo_pin' }
    $manifest = (PlainFile (Join-Path $Repo 'crates/test-harness/Cargo.toml') 524288).FullName
    $build = NewPlainDirectory $Root 'build'
    $oldRustc = $env:RUSTC
    try {
        $env:RUSTC = $rustc
        $r = InvokeChild $cargo @('metadata','--locked','--no-deps','--format-version','1','--manifest-path',$manifest) $Repo 60 4194304 1048576
        RequireSuccess $r 'cargo_metadata'
        $metadata = $r.Stdout | ConvertFrom-Json -Depth 100
        $pkg = @($metadata.packages | Where-Object {
            $_.name -ceq 'gge-test-harness' -and !$_.source -and [IO.Path]::GetFullPath($_.manifest_path) -ieq $manifest
        })
        if ($pkg.Count -ne 1) { Refuse 'cargo_package' }
        $r = InvokeChild $cargo @('build','--locked','--release','-p','gge-test-harness','--example','cloud_capture_verify',
            '--example','cloud_capture_preview','--target','x86_64-pc-windows-msvc','--target-dir',$build,'--message-format=json') $Repo 2700 16777216 2097152
        RequireSuccess $r 'cargo_build_tools'
    } finally { [Environment]::SetEnvironmentVariable('RUSTC',$oldRustc,'Process') }
    $events = @($r.Stdout -split '\r?\n' | Where-Object { $_ } | ForEach-Object {
        $event = ConvertFrom-Json -InputObject $_ -Depth 100
        if ($event.reason -ceq 'compiler-artifact' -and $event.package_id -ceq $pkg[0].id) { $event }
    })
    $tools = [ordered]@{}
    foreach ($name in @('cloud_capture_verify','cloud_capture_preview')) {
        $found = @($events | Where-Object { $_.target.name -ceq $name -and $_.executable })
        if ($found.Count -ne 1) { Refuse 'cargo_executable_identity' }
        $event = $found[0]
        $path = [IO.Path]::GetFullPath($event.executable)
        $expected = Join-Path $build "x86_64-pc-windows-msvc/release/examples/$name.exe"
        $source = (PlainFile (Join-Path $Repo "crates/test-harness/examples/$name.rs") 524288).FullName
        if (@($event.target.kind).Count -ne 1 -or $event.target.kind[0] -cne 'example' -or
            $event.profile.test -isnot [bool] -or $event.profile.test -ne $false -or
            [IO.Path]::GetFullPath($event.target.src_path) -ine $source -or
            [IO.Path]::GetFullPath($event.manifest_path) -ine $manifest -or
            $path -ine [IO.Path]::GetFullPath($expected) -or
            @($event.filenames | Where-Object { [IO.Path]::GetFullPath($_) -ieq $path }).Count -ne 1) { Refuse 'cargo_target_receipt' }
        $file = AssertPe $path
        $tools[$name] = [pscustomobject]@{
            Path = $file.FullName
            Length = $file.Length
            Sha = (Sha $path 16777216)
        }
    }
    return $tools
}

function CaptureInventory([string]$Directory) {
    $expected = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($name in $Reports.Keys) { [void]$expected.Add($name) }
    for ($tick=0; $tick -lt 1800; $tick++) {
        $stem = 'frame-{0:D4}' -f $tick
        [void]$expected.Add("$stem.rgba32f")
        [void]$expected.Add("$stem.png")
    }
    [void](PlainDirectory $Directory)
    $items = @(Get-ChildItem -LiteralPath $Directory -Force)
    if ($items.Count -ne 3605 -or $expected.Count -ne 3605) { Refuse 'capture_inventory_count' }
    $total = 0L
    foreach ($item in $items) {
        if (!$expected.Remove($item.Name) -or $item -isnot [IO.FileInfo] -or
            ($item.Attributes -band ([IO.FileAttributes]::Hidden -bor [IO.FileAttributes]::ReparsePoint)) -ne 0) {
            Refuse 'capture_inventory_member'
        }
        $total += $item.Length
        if ($item.Length -lt 1 -or $total -gt $CaptureLimit) { Refuse 'capture_inventory_bound' }
        if ($Reports.Contains($item.Name)) {
            if ($item.Length -gt $Reports[$item.Name]) { Refuse 'capture_report_bound' }
        } elseif ($item.Extension -ceq '.rgba32f') {
            if ($item.Length -ne 589824) { Refuse 'capture_raw_bound' }
        } elseif ($item.Extension -ceq '.png') {
            if ($item.Length -gt 524288) { Refuse 'capture_png_bound' }
        } else { Refuse 'capture_member_kind' }
    }
    if ($expected.Count -ne 0) { Refuse 'capture_inventory_missing' }
}
function ReportHashes([string]$Directory) {
    $hashes = [ordered]@{}
    foreach ($name in $Reports.Keys) { $hashes[$name] = Sha (Join-Path $Directory $name) $Reports[$name] }
    return $hashes
}
function RequireHashes([string]$Directory, $Hashes, $Limits) {
    foreach ($name in $Hashes.Keys) {
        if ((Sha (Join-Path $Directory $name) $Limits[$name]) -cne $Hashes[$name]) { Refuse 'verified_input_changed' }
    }
}
function TimingSummary([string]$Path) {
    # The full native verifier has already validated exact query inventory,
    # state transitions, raw calibration and the report receipt. Independently
    # repeat the bounded numeric conversion for this single-run summary.
    $text = ReadText $Path $Reports['gpu-queries.csv']
    $lines = $text.Split([char]10)
    if ($lines.Count -ne 3602 -or $lines[-1] -cne '' -or
        $lines[0] -cne 'frame,driver,pass,status,start_tick,end_tick,frequency_hz,elapsed_ns,native_hresult') {
        Refuse 'summary_query_inventory'
    }
    $passNames = @('cloud_march','cloud_temporal_resolve')
    $summaries = [Collections.Generic.List[object]]::new()
    for ($pass=0; $pass -lt 2; $pass++) {
        $values = [Collections.Generic.List[System.Numerics.BigInteger]]::new()
        $unavailable = 0
        $noDispatch = 0
        for ($frame=1; $frame -le 1800; $frame++) {
            $row = $lines[$pass * 1800 + $frame].Split([char]',')
            if ($row.Count -ne 9 -or $row[0] -cne [string]$frame -or $row[1] -cne 'warp' -or
                $row[2] -cne $passNames[$pass]) { Refuse 'summary_query_order' }
            if ($row[3] -ceq 'valid') {
                foreach ($k in 4..7) {
                    if ($row[$k] -cnotmatch '^(0|[1-9][0-9]{0,38})$') { Refuse 'summary_numeric_spelling' }
                }
                $a = [System.Numerics.BigInteger]::Parse($row[4], [Globalization.CultureInfo]::InvariantCulture)
                $b = [System.Numerics.BigInteger]::Parse($row[5], [Globalization.CultureInfo]::InvariantCulture)
                $hz = [System.Numerics.BigInteger]::Parse($row[6], [Globalization.CultureInfo]::InvariantCulture)
                $ns = [System.Numerics.BigInteger]::Parse($row[7], [Globalization.CultureInfo]::InvariantCulture)
                if ($a -gt $b -or $b -gt [System.Numerics.BigInteger]::new([uint64]::MaxValue) -or $hz -le 0 -or $hz -gt [System.Numerics.BigInteger]::new([uint64]::MaxValue) -or
                    $row[8] -cne '' -or [System.Numerics.BigInteger]::Divide(($b - $a) * [System.Numerics.BigInteger]::new(1000000000), $hz) -ne $ns) {
                    Refuse 'summary_numeric_calibration'
                }
                $values.Add($ns)
            } else {
                if (@($row[4..7] | Where-Object { $_ -cne '' }).Count -ne 0) { Refuse 'summary_unavailable_numeric' }
                if ($row[3] -ceq 'no_dispatch') { $noDispatch++ } else { $unavailable++ }
            }
        }
        $count = $values.Count
        if ($count + $unavailable + $noDispatch -ne 1800) { Refuse 'summary_denominator' }
        $min = $null; $median = $null; $p95 = $null; $max = $null
        if ($count -gt 0) {
            $values.Sort()
            $min = $values[0].ToString([Globalization.CultureInfo]::InvariantCulture)
            $median = $values[[int][Math]::Ceiling($count * 0.5) - 1].ToString([Globalization.CultureInfo]::InvariantCulture)
            $p95 = $values[[int][Math]::Ceiling($count * 0.95) - 1].ToString([Globalization.CultureInfo]::InvariantCulture)
            $max = $values[$count-1].ToString([Globalization.CultureInfo]::InvariantCulture)
        }
        $summaries.Add([ordered]@{
            pass = $passNames[$pass]; planned_frames = 1800; dispatched_frames = 1800 - $noDispatch
            valid = $count; unavailable = $unavailable; no_dispatch = $noDispatch
            min_ns = $min; p50_ns = $median; p95_ns = $p95; max_ns = $max
        })
    }
    return $summaries.ToArray()
}
function CheckControl($Control) {
    CheckSource
    if ($Control.source_commit -cne $env:GITHUB_SHA -or $Control.source_tree -cne (GitOne @('rev-parse','HEAD^{tree}')) -or
        $Control.lock_sha256 -cne (Sha (Join-Path $Repo 'Cargo.lock') 1048576) -or
        $Control.ordinary_workflow_sha256 -cne (Sha (Join-Path $Repo '.github/workflows/check.yml') 524288) -or
        $Control.ordinary_run_id -cne $RunId -or $Control.artifact_id -cne $ArtifactId -or
        $Control.artifact_sha256 -cne $Digest -or $Control.artifact_size -lt 1 -or
        $Control.artifact_size -gt $InputZipLimit -or $Control.ordinary_job_id -cnotmatch '^[1-9][0-9]{0,18}$') {
        Refuse 'control_identity'
    }
}
function Capture {
    if ($env:GH_TOKEN -or $env:GITHUB_TOKEN) { Refuse 'native_token_not_permitted' }
    $rootItem = PlainDirectory $env:GGE_CAPTURE_ROOT
    if ($rootItem.Parent.FullName -ine $Temp -or $rootItem.Name -cnotmatch '^gge-p061-[0-9a-f]{32}$') { Refuse 'run_root_identity' }
    $root = $rootItem.FullName
    AssertNames $root @('control.json','download')
    $control = ReadText (Join-Path $root 'control.json') 8192 | ConvertFrom-Json
    CheckControl $control
    $controlSha = Sha (Join-Path $root 'control.json') 8192
    $inputHashes = ExtractInput $root $control
    $inputRoot = Join-Path $root 'input'
    $bundle = (PlainDirectory (Join-Path $inputRoot 'bundle')).FullName
    $harness = (AssertPe (Join-Path $inputRoot 'gge-test-harness.exe')).FullName
    if ([IO.DriveInfo]::new($rootItem.Root.Name).AvailableFreeSpace -lt 8589934592L) { Refuse 'prebuild_free_space' }
    $tools = BuildTools $root
    RequireHashes $inputRoot $inputHashes $InputMembers
    CheckControl $control
    # Native capture, full verification and AVI can coexist within the bounded
    # disk envelope; this tests actual free bytes after the only tools build.
    $drive = [IO.DriveInfo]::new($rootItem.Root.Name)
    if ($drive.AvailableFreeSpace -lt 6442450944L) { Refuse 'capture_free_space' }
    $capture = Join-Path $root 'capture'
    if (Test-Path -LiteralPath $capture) { Refuse 'capture_already_exists' }
    $result = InvokeChild $harness @('--cloud-lab','--cloud-bundle',$bundle,'--warp','--cloud-quality','balanced',
        '--export-cloud-light-cycle',$capture) $root 9000 65536 65536
    RequireSuccess $result 'native_capture_failed'
    $manifestHash = $inputHashes['bundle/manifest.json']
    if ($result.Stdout -cnotmatch '(?m)^captured 1800 owned native frames at scripted 30 Hz \(not measured FPS\); completion awaits final native audit\r?$' -or
        $result.Stdout -cnotmatch ('(?m)^PASS owned cloud driver=warp adapter="[^"\r\n]{1,128}" software_adapter=true feature_level=0xb[01]00 quality_steps=32 manifest_sha256=' + $manifestHash + '\r?$')) {
        Refuse 'native_capture_receipt'
    }
    CaptureInventory $capture
    $reportHashes = ReportHashes $capture
    if ($reportHashes['manifest.json'] -cne $manifestHash) { Refuse 'capture_manifest_mismatch' }
    # Keep original actual WARP adapter metadata only if its closed name
    # cannot contain a path, control, personal identifier syntax or extra CSV.
    $meta = ReadText (Join-Path $capture 'capture.csv') $Reports['capture.csv']
    if ($meta -cnotmatch '(?m)^driver,warp$' -or $meta -cnotmatch '(?m)^software_adapter,true$' -or
        $meta -cnotmatch '(?m)^quality_steps,32$' -or $meta -cnotmatch '(?m)^adapter,"Microsoft Basic Render Driver"$') {
        Refuse 'capture_adapter_not_expected_warp'
    }
    $verify = $tools['cloud_capture_verify']
    $preview = $tools['cloud_capture_preview']
    if ((Sha $verify.Path 16777216) -cne $verify.Sha -or (Sha $preview.Path 16777216) -cne $preview.Sha) { Refuse 'tools_changed' }
    $result = InvokeChild $verify.Path @('--capture',$capture,'--bundle',$bundle) $root 1200 65536 65536
    RequireSuccess $result 'full_verifier_failed'
    if ($result.Stdout -cnotmatch '(?m)^PASS cloud capture internal consistency only; frames=1800 scripted_timebase=30Hz scripted_content=60s raw_and_png_verified=1800 .* driver_claim=warp .* quality_steps=32\r?$' -or
        $result.Stdout -cnotmatch '(?m)^Verified exact authored light-cycle schema; true original no-dispatch rows march=[0-9]+ resolve=[0-9]+\r?$') {
        Refuse 'full_verifier_receipt'
    }
    RequireHashes $capture $reportHashes $Reports
    RequireHashes $inputRoot $inputHashes $InputMembers
    $stage = NewPlainDirectory $root 'delivery'
    $result = InvokeChild $preview.Path @('--capture',$capture,'--bundle',$bundle,'--output-parent',$stage,'--name',$VideoName) $root 2400 65536 65536
    RequireSuccess $result 'lossless_preview_failed'
    $video = PlainFile (Join-Path $stage $VideoName) $VideoLimit
    $marker = [regex]::Matches($result.Stdout, '(?m)^PASS cloud preview AVI1/MPNG frames=1800 timebase=30/1 scripted_content_seconds=60 extent=256x144 bytes=([0-9]+) exact_original_png_packets=1800 independently_decoded_raw_compared=1800 audio_streams=0\r?$')
    if ($marker.Count -ne 1 -or $marker[0].Groups[1].Value -cne [string]$video.Length) { Refuse 'lossless_preview_receipt' }
    CaptureInventory $capture
    RequireHashes $capture $reportHashes $Reports
    RequireHashes $inputRoot $inputHashes $InputMembers
    if ((Sha $verify.Path 16777216) -cne $verify.Sha -or (Sha $preview.Path 16777216) -cne $preview.Sha -or
        (Sha (Join-Path $root 'control.json') 8192) -cne $controlSha) { Refuse 'final_tool_or_control_changed' }
    CheckControl $control
    $timings = @(TimingSummary (Join-Path $capture 'gpu-queries.csv'))
    $timingEligible = $timings.Count -eq 2 -and $timings[0].valid -gt 0 -and $timings[1].valid -gt 0
    AssertNames $stage @($VideoName)
    $published = [ordered]@{}
    $published[$VideoName] = [ordered]@{ bytes=$video.Length; sha256=(Sha $video.FullName $VideoLimit) }
    foreach ($name in $Reports.Keys) {
        $before = CopyNew (Join-Path $capture $name) (Join-Path $stage $name) $Reports[$name]
        if ($before -cne $reportHashes[$name]) { Refuse 'published_report_mismatch' }
        $published[$name] = [ordered]@{ bytes=(PlainFile (Join-Path $stage $name) $Reports[$name]).Length; sha256=$before }
    }
    $readmePath = Join-Path $stage 'README.md'
    $readmeSha = CopyNew (Join-Path $Repo 'crates/test-harness/cloud-capture-acceptance.md') $readmePath 16384
    $published['README.md'] = [ordered]@{ bytes=(PlainFile $readmePath 16384).Length; sha256=$readmeSha }
    $provenance = [ordered]@{
        schema = 'gge_owned_cloud_capture_evidence_v1'
        scope = 'owned_synthetic_light_cycle_warp_not_game'
        source_commit = $control.source_commit; source_tree = $control.source_tree
        lock_sha256 = $control.lock_sha256; ordinary_workflow_sha256 = $control.ordinary_workflow_sha256
        ordinary_run_id = $control.ordinary_run_id; ordinary_job_id = $control.ordinary_job_id
        capture_workflow_run_id = $env:GITHUB_RUN_ID; capture_workflow_run_attempt = $env:GITHUB_RUN_ATTEMPT
        input_artifact_id = $control.artifact_id; input_zip_sha256 = $Digest; input_zip_bytes = $control.artifact_size
        capture_workflow_sha256 = (Sha (Join-Path $Repo '.github/workflows/owned-cloud-capture.yml') 524288)
        capture_script_sha256 = (Sha (Join-Path $Repo 'scripts/run-owned-cloud-capture.ps1') 524288)
        input_member_sha256 = $inputHashes
        verifier_tools = [ordered]@{
            cloud_capture_verify = [ordered]@{ sha256=$verify.Sha; bytes=$verify.Length }
            cloud_capture_preview = [ordered]@{ sha256=$preview.Sha; bytes=$preview.Length }
            rust = '1.100.1'; target = 'x86_64-pc-windows-msvc'
        }
        capture = [ordered]@{
            driver='warp'; software_adapter=$true; quality_steps=32; frames=1800
            width=256; height=144; scripted_timebase='30/1'; scripted_content_seconds=60
            native_complete=$true; raw_png_internal_verifier=$true; avi_packet_raw_readback=$true
        }
        timing_scope = 'single_owned_warp_run_per_pass_calibrated_intervals_not_fps'
        timing_per_pass = $timings; timing_has_valid_each_pass = $timingEligible
        visual_review = 'pending'; physical_hardware = 'not_measured'; gta = 'not_verified'; p061_closed = $false
        published_payloads = $published
    }
    $provenanceText = ($provenance | ConvertTo-Json -Depth 12) + [char]10
    $provenanceSha = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($Utf8.GetBytes($provenanceText))).ToLowerInvariant()
    WriteNewText (Join-Path $stage 'provenance.json') $provenanceText 65536
    if ((Sha (Join-Path $stage 'provenance.json') 65536) -cne $provenanceSha) { Refuse 'provenance_changed' }
    AssertNames $stage @($VideoName,'manifest.json','capture.csv','frames.csv','gpu-queries.csv','complete.txt','provenance.json','README.md')
    $total = 0L
    foreach ($item in @(Get-ChildItem -LiteralPath $stage -Force)) {
        $limit = if ($item.Name -ceq $VideoName) { $VideoLimit } elseif ($item.Name -ceq 'provenance.json') { 65536 } elseif ($item.Name -ceq 'README.md') { 16384 } else { $Reports[$item.Name] }
        $f = PlainFile $item.FullName $limit
        $total += $f.Length
        if ($item.Name -cne 'provenance.json' -and
            ($f.Length -ne $published[$item.Name].bytes -or (Sha $f.FullName $limit) -cne $published[$item.Name].sha256)) {
            Refuse 'final_stage_changed'
        }
    }
    if ($total -gt $StageLimit) { Refuse 'final_stage_bound' }
    RequireHashes $inputRoot $inputHashes $InputMembers
    $downloaded = @(Get-ChildItem -LiteralPath (Join-Path $root 'download') -Force)
    if ($downloaded.Count -ne 1 -or (Sha $downloaded[0].FullName $InputZipLimit) -cne $Digest -or
        (Sha (Join-Path $stage 'provenance.json') 65536) -cne $provenanceSha) { Refuse 'final_archive_or_provenance_changed' }
    CheckControl $control
    Output 'stage' $stage
    $timingLabel = if ($timingEligible) {'valid_each_pass'} else {'partial_no_valid_interval_for_one_or_both_passes'}
    Write-Output "PASS verified owned WARP cloud capture: frames=1800 exact AVI packets=1800 staged_files=8 bytes=$total timing=$timingLabel visual_review=pending physical=not_measured GTA=not_verified."
}

try {
    if (!$IsWindows -or $env:RUNNER_OS -cne 'Windows' -or $env:RUNNER_ARCH -cne 'X64' -or
        $env:GITHUB_ACTIONS -cne 'true' -or $env:GITHUB_EVENT_NAME -cne 'workflow_dispatch' -or
        $env:GITHUB_REPOSITORY -cne $RepoName -or $env:GITHUB_REF -cne 'refs/heads/main' -or
        $env:GITHUB_SHA -cnotmatch '^[0-9a-f]{40}$' -or $env:GITHUB_RUN_ID -cnotmatch '^[1-9][0-9]{0,18}$' -or
        $env:GITHUB_RUN_ATTEMPT -cne '1') { Refuse 'explicit_hosted_main_dispatch_only' }
    $RunId = $env:GGE_CAPTURE_ORDINARY_RUN
    $ArtifactId = $env:GGE_CAPTURE_ARTIFACT
    $Digest = $env:GGE_CAPTURE_DIGEST
    if ($RunId -cnotmatch '^[1-9][0-9]{0,18}$' -or $ArtifactId -cnotmatch '^[1-9][0-9]{0,18}$' -or
        $Digest -cnotmatch '^[0-9a-f]{64}$') { Refuse 'manual_input_spelling' }
    $Repo = (PlainDirectory (Join-Path $PSScriptRoot '..')).FullName
    if ((PlainDirectory $env:GITHUB_WORKSPACE).FullName -ine $Repo) { Refuse 'workspace_identity' }
    $Temp = (PlainDirectory $env:RUNNER_TEMP).FullName
    if ($Temp -ieq $Repo -or $Temp.StartsWith($Repo + '\', [StringComparison]::OrdinalIgnoreCase)) { Refuse 'runner_temp_inside_source' }
    CheckSource
    if ($Mode -ceq 'Preflight') { Preflight } else { Capture }
} catch {
    $code = 'unverified_capture_failure'
    if ($_.Exception.Message -cmatch '^p061:[a-z0-9_]+$') { $code = $_.Exception.Message.Substring(5) }
    # Never echo arbitrary native/Cargo/API errors or private runner paths.
    Write-Error "Owned cloud capture refused: $code" -ErrorAction Continue
    exit 1
}
