#requires -Version 5.1
# Unsigned developer validation runner; explicitly invoked by the hardware owner.
# No install, game, network, automatic upload, device reset or driver fallback.
[CmdletBinding()]
param([switch]$Hardware, [string]$OutputDirectory)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (!$Hardware -or [string]::IsNullOrWhiteSpace($OutputDirectory) -or $env:OS -cne 'Windows_NT' -or ![Environment]::Is64BitProcess -or $env:PROCESSOR_ARCHITECTURE -cne 'AMD64') {
    throw 'Explicit -Hardware and a new absolute local -OutputDirectory in x64 Windows PowerShell are required.'
}
$utf8 = [Text.UTF8Encoding]::new($false, $true)
$lf = [string][char]10
$names = @('owned_lifecycle.exe', 'pass_state.exe', 'post_state.exe', 'owned_resource_qualification.exe', 'run-owned-hardware-qualification.ps1', 'README.md')

function Get-PlainDirectory([string]$Path) {
    $dir = Get-Item -LiteralPath $Path -Force
    if (!$dir.PSIsContainer -or ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw 'Directory must be ordinary.' }
    for ($ancestor = $dir.Parent; $null -ne $ancestor; $ancestor = $ancestor.Parent) {
        if (($ancestor.Attributes -band [IO.FileAttributes]::Directory) -eq 0 -or ($ancestor.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw 'Directory ancestry refused.' }
    }
    return $dir
}
function Get-PlainFile([string]$Path) {
    $file = Get-Item -LiteralPath $Path -Force
    if ($file.PSIsContainer -or $file.Length -le 0 -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw 'Expected an ordinary nonempty file.' }
    [void](Get-PlainDirectory $file.Directory.FullName)
    return $file
}
function Get-Sha([string]$Path) {
    return (Get-FileHash -LiteralPath (Get-PlainFile $Path).FullName -Algorithm SHA256).Hash.ToLowerInvariant()
}
# Windows PowerShell 5.1 and PowerShell Core: emit only in-memory P/Invoke
# signatures, no Add-Type compiler/temp files or external executable. An
# unavailable API/identity/ConstrainedLanguageMode is an ordinary refusal.
function Add-DirectoryMethod($Builder, [string]$Name, [type]$Result, [type[]]$Parameters) {
    $attributes = [Reflection.MethodAttributes]::Public -bor [Reflection.MethodAttributes]::Static -bor [Reflection.MethodAttributes]::PinvokeImpl
    $method = $Builder.DefinePInvokeMethod($Name, 'kernel32.dll', $Name, $attributes, [Reflection.CallingConventions]::Standard, $Result, $Parameters, [Runtime.InteropServices.CallingConvention]::Winapi, [Runtime.InteropServices.CharSet]::Unicode)
    $method.SetImplementationFlags($method.GetMethodImplementationFlags() -bor [Reflection.MethodImplAttributes]::PreserveSig)
}
function New-DirectoryInterop {
    $name = [Reflection.AssemblyName]::new('GgeOwnedDirectoryProof_' + [Guid]::NewGuid().ToString('N'))
    if ($PSVersionTable.PSEdition -ceq 'Desktop') {
        $assembly = [AppDomain]::CurrentDomain.DefineDynamicAssembly($name, [Reflection.Emit.AssemblyBuilderAccess]::Run)
    } else {
        $assembly = [Reflection.Emit.AssemblyBuilder]::DefineDynamicAssembly($name, [Reflection.Emit.AssemblyBuilderAccess]::Run)
    }
    $module = $assembly.DefineDynamicModule($name.Name)
    $flags = [Reflection.TypeAttributes]::Public -bor [Reflection.TypeAttributes]::Abstract -bor [Reflection.TypeAttributes]::Sealed
    $builder = $module.DefineType('NativeDirectory', $flags)
    $safe = [Microsoft.Win32.SafeHandles.SafeFileHandle]
    Add-DirectoryMethod $builder 'CreateFileW' ([IntPtr]) @([string],[uint32],[uint32],[IntPtr],[uint32],[uint32],[IntPtr])
    Add-DirectoryMethod $builder 'GetFinalPathNameByHandleW' ([uint32]) @($safe,[Text.StringBuilder],[uint32],[uint32])
    Add-DirectoryMethod $builder 'GetFileInformationByHandleEx' ([bool]) @($safe,[int],[IntPtr],[uint32])
    Add-DirectoryMethod $builder 'CreateDirectoryW' ([bool]) @([string],[IntPtr])
    return $builder.CreateType()
}
function Read-PhysicalDirectory([type]$Native, [Microsoft.Win32.SafeHandles.SafeFileHandle]$Handle) {
    if ($Handle.IsInvalid -or $Handle.IsClosed) { throw 'Directory identity handle unavailable.' }
    $buffer = [Text.StringBuilder]::new(32768)
    # FILE_NAME_NORMALIZED | VOLUME_NAME_GUID, not a DOS drive/short name.
    $count = [uint32]($Native.GetMethod('GetFinalPathNameByHandleW').Invoke($null, [object[]]@($Handle,$buffer,[uint32]$buffer.Capacity,[uint32]1)))
    if ($count -eq 0 -or $count -ge $buffer.Capacity -or $count -ne $buffer.Length) { throw 'Normalized volume path unavailable.' }
    $path = $buffer.ToString()
    $volumePattern = '^\\\\\?\\Volume\{[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}\}\\([^:/\x00-\x1f]*)$'
    $match = [regex]::Match($path, $volumePattern, [Text.RegularExpressions.RegexOptions]::CultureInvariant)
    if (!$match.Success) { throw 'Physical volume path is not a qualified local GUID path.' }
    $relative = $match.Groups[1].Value.TrimEnd('\')
    if ($relative.Length -gt 0) {
        foreach ($part in $relative.Split([char]92)) {
            if ($part -ceq '' -or $part -ceq '.' -or $part -ceq '..') { throw 'Ambiguous normalized directory component.' }
        }
    }
    # Actual FILE_ATTRIBUTE_TAG_INFO and FILE_ID_INFO (volume serial plus
    # 128-bit file ID). No device/LUID/private filesystem IDs in reports.
    $memory = [Runtime.InteropServices.Marshal]::AllocHGlobal(24)
    try {
        $zero = [byte[]]::new(24)
        [Runtime.InteropServices.Marshal]::Copy($zero,0,$memory,24)
        if (!$Native.GetMethod('GetFileInformationByHandleEx').Invoke($null, [object[]]@($Handle,[int]9,$memory,[uint32]8))) { throw 'Actual directory attribute/tag query unavailable.' }
        $attributes = [Runtime.InteropServices.Marshal]::ReadInt32($memory,0)
        $tag = [Runtime.InteropServices.Marshal]::ReadInt32($memory,4)
        if (($attributes -band 0x10) -eq 0 -or ($attributes -band 0x400) -ne 0 -or $tag -ne 0) { throw 'Actual directory is not an ordinary directory.' }
        [Runtime.InteropServices.Marshal]::Copy($zero,0,$memory,24)
        if (!$Native.GetMethod('GetFileInformationByHandleEx').Invoke($null, [object[]]@($Handle,[int]18,$memory,[uint32]24))) { throw 'Actual directory file identity unavailable.' }
        $id = [byte[]]::new(24)
        [Runtime.InteropServices.Marshal]::Copy($memory,$id,0,24)
        if (@($id[0..7] | Where-Object { $_ -ne 0 }).Count -eq 0 -or @($id[8..23] | Where-Object { $_ -ne 0 }).Count -eq 0) { throw 'Ambiguous physical directory identity.' }
        return [pscustomobject]@{canonical=$path.TrimEnd('\');identity=[Convert]::ToBase64String($id)}
    } finally { [Runtime.InteropServices.Marshal]::FreeHGlobal($memory) }
}
function Open-NativeDirectory([type]$Native, [string]$Path) {
    # FILE_READ_ATTRIBUTES, SHARE_READ|SHARE_WRITE (no DELETE),
    # OPEN_EXISTING, BACKUP_SEMANTICS|OPEN_REPARSE_POINT.
    $raw = [IntPtr]($Native.GetMethod('CreateFileW').Invoke($null, [object[]]@($Path,[uint32]0x80,[uint32]3,[IntPtr]::Zero,[uint32]3,[uint32]0x02200000,[IntPtr]::Zero)))
    if ($raw -eq [IntPtr]::Zero -or $raw.ToInt64() -eq -1) { throw 'Cannot hold exact physical directory.' }
    $handle = [Microsoft.Win32.SafeHandles.SafeFileHandle]::new($raw,$true)
    try {
        $actual = Read-PhysicalDirectory $Native $handle
        return [pscustomobject]@{path=$Path;handle=$handle;canonical=$actual.canonical;identity=$actual.identity}
    } catch { $handle.Dispose(); throw }
}
function Open-PlainPhysicalDirectory([type]$Native, [string]$Path) {
    return (Open-NativeDirectory $Native (Get-PlainDirectory $Path).FullName)
}
function Same-PhysicalDirectory($A, $B) {
    return ($A.identity -ceq $B.identity -and $A.canonical -ieq $B.canonical)
}
function In-PhysicalDirectory([string]$Path, [string]$Root) {
    return ($Path.Equals($Root, [StringComparison]::OrdinalIgnoreCase) -or $Path.StartsWith($Root + '\', [StringComparison]::OrdinalIgnoreCase))
}
function Confirm-PhysicalDirectory([type]$Native, $Held) {
    $current = Read-PhysicalDirectory $Native $Held.handle
    if (!(Same-PhysicalDirectory $current $Held)) { throw 'Held physical directory identity/path changed.' }
    $reopened = Open-PlainPhysicalDirectory $Native $Held.path
    try {
        if (!(Same-PhysicalDirectory $reopened $Held)) { throw 'Lexical path no longer resolves to the same physical directory.' }
    } finally { $reopened.handle.Dispose() }
}
function Confirm-RunDirectories([type]$Native, $Bundle, $Parent, $Output, [string]$Expected) {
    Confirm-PhysicalDirectory $Native $Bundle
    Confirm-PhysicalDirectory $Native $Parent
    Confirm-PhysicalDirectory $Native $Output
    if ($Output.canonical -ine $Expected -or $Output.identity -ceq $Bundle.identity -or $Output.identity -ceq $Parent.identity -or (In-PhysicalDirectory $Output.canonical $Bundle.canonical) -or (In-PhysicalDirectory $Bundle.canonical $Output.canonical)) { throw 'Physical output location intersects protected bundle/parent.' }
}

function Read-UInt([string]$Text) {
    if ($Text -cnotmatch '^(0|[1-9][0-9]{0,9})$') { throw 'Noncanonical unsigned numeric receipt.' }
    $number = [uint32]0
    if (![uint32]::TryParse($Text, [Globalization.NumberStyles]::None, [Globalization.CultureInfo]::InvariantCulture, [ref]$number)) { throw 'Unsigned receipt out of range.' }
    return $number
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
        if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne 0x8664 -or $reader.ReadUInt16() -eq 0) { throw 'Expected native x64 PE.' }
        $stream.Position = [long]$offset + 20
        $optional = $reader.ReadUInt16()
        $flags = $reader.ReadUInt16()
        if ($optional -lt 112 -or [long]$offset + 24 + $optional -gt $stream.Length -or ($flags -band 2) -eq 0 -or ($flags -band 0x2000) -ne 0 -or $reader.ReadUInt16() -ne 0x20b) { throw 'Expected PE32+ executable, not DLL.' }
    } finally { $stream.Dispose() }
}
function Read-Bundle([string]$Bundle) {
    [void](Get-PlainDirectory $Bundle)
    $children = @(Get-ChildItem -LiteralPath $Bundle -Force)
    $expectedNames = @($names + 'manifest.txt')
    if ($children.Count -ne $expectedNames.Count) { throw 'Unexpected bundle inventory.' }
    foreach ($name in $expectedNames) {
        if (@($children | Where-Object Name -CEQ $name).Count -ne 1) { throw 'Unexpected bundle name.' }
        [void](Get-PlainFile (Join-Path $Bundle $name))
    }
    $manifestPath = (Get-PlainFile (Join-Path $Bundle 'manifest.txt')).FullName
    if ((Get-Item -LiteralPath $manifestPath).Length -gt 4096) { throw 'Manifest size refused.' }
    $stream = [IO.File]::Open($manifestPath, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    try {
        if ($stream.Length -le 0 -or $stream.Length -gt 4096) { throw 'Manifest size refused.' }
        $rawBytes = [byte[]]::new([int]$stream.Length)
        $offset = 0
        while ($offset -lt $rawBytes.Length) {
            $read = $stream.Read($rawBytes, $offset, $rawBytes.Length - $offset)
            if ($read -le 0) { throw 'Incomplete manifest read.' }
            $offset += $read
        }
        if ($stream.ReadByte() -ne -1) { throw 'Manifest grew while reading.' }
        $raw = $utf8.GetString($rawBytes)
    } finally { $stream.Dispose() }
    $lines = $raw.Split([char]10)
    if ($lines.Count -ne 14 -or $lines[13] -cne '' -or $lines[0] -cne 'GGE_OWNED_HARDWARE_QUALIFICATION_BUNDLE_V1' -or $lines[1] -cnotmatch '^source_commit=([0-9a-f]{40})$') { throw 'Invalid closed bundle manifest.' }
    $commit = $Matches[1]
    if ($lines[2] -cnotmatch '^source_tree=([0-9a-f]{40})$') { throw 'Invalid source tree.' }
    $tree = $Matches[1]
    if ($lines[3] -cnotmatch '^cargo_lock_sha256=([0-9a-f]{64})$') { throw 'Invalid lock identity.' }
    $lock = $Matches[1]
    if ($lines[4] -cne 'rustc_version=1.100.1' -or $lines[5] -cne 'target=x86_64-pc-windows-msvc' -or $lines[6] -cne 'scope=unsigned_developer_owned_not_hardware_acceptance') { throw 'Unqualified bundle target/scope.' }
    $entries = [ordered]@{}
    for ($i = 0; $i -lt $names.Count; $i++) {
        $name = $names[$i]
        $pattern = '^sha256=([0-9a-f]{64}),bytes=([1-9][0-9]{0,8}),file=' + [regex]::Escape($name) + '$'
        if ($lines[7 + $i] -cnotmatch $pattern) { throw 'Invalid exact manifest file entry.' }
        $sha = $Matches[1]
        $size = Read-UInt $Matches[2]
        $file = Get-PlainFile (Join-Path $Bundle $name)
        $limit = if ($name.EndsWith('.exe', [StringComparison]::Ordinal)) { 134217728 } else { 2097152 }
        if ($size -gt $limit -or $file.Length -ne $size -or (Get-Sha $file.FullName) -cne $sha) { throw 'Bundle file size or SHA-256 mismatch.' }
        if ($name.EndsWith('.exe', [StringComparison]::Ordinal)) { Assert-PE $file.FullName }
        $entries[$name] = $sha
    }
    return [pscustomobject]@{commit=$commit;tree=$tree;lock=$lock;manifest=(Get-Sha $manifestPath);entries=$entries}
}

function Write-NewText([string]$Directory, [string]$Name, [string]$Text) {
    # Only a caller-selected fresh directory under an ordinary local parent.
    [void](Get-PlainDirectory $Directory)
    $bytes = $utf8.GetBytes($Text)
    if ($bytes.Length -gt 131072) { throw 'Local receipt exceeds bound.' }
    $path = Join-Path $Directory $Name
    $stream = [IO.File]::Open($path, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
    try { $stream.Write($bytes, 0, $bytes.Length) } finally { $stream.Dispose() }
}

function Invoke-OwnedChild([string]$Exe, [string]$Arguments, [string]$Directory, [int]$Seconds) {
    # Do not log arbitrary stdout/stderr. Read bounded streams in parallel so
    # a real child cannot block on a full pipe. On deadline, stop only this child.
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = (Get-PlainFile $Exe).FullName
    $info.Arguments = $Arguments
    $info.WorkingDirectory = (Get-PlainDirectory $Directory).FullName
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.StandardOutputEncoding = $utf8
    $info.StandardErrorEncoding = $utf8
    # No inherited libtest selection/timing/stack overrides; never modify
    # the user's environment, only the four explicitly invoked child processes.
    foreach ($key in @($info.EnvironmentVariables.Keys)) {
        if ($key -like 'RUST_TEST_*' -or $key -in @('RUST_MIN_STACK', 'RUST_BACKTRACE', 'RUST_LIB_BACKTRACE')) { $info.EnvironmentVariables.Remove($key) }
    }
    $process = [Diagnostics.Process]::new()
    $process.StartInfo = $info
    $started = $false
    $status = 'exited'
    $code = $null
    $stdout = ''
    $stderrLength = 0
    try {
        $started = $process.Start()
        if (!$started) { throw 'Owned child did not start.' }
        $streams = @(
            @{reader=$process.StandardOutput; buffer=[char[]]::new(2048); task=$null; text=[Text.StringBuilder]::new(); done=$false},
            @{reader=$process.StandardError; buffer=[char[]]::new(2048); task=$null; text=[Text.StringBuilder]::new(); done=$false}
        )
        foreach ($s in $streams) { $s.task = $s.reader.ReadAsync($s.buffer, 0, $s.buffer.Length) }
        $watch = [Diagnostics.Stopwatch]::StartNew()
        :pump while ($true) {
            foreach ($s in $streams) {
                if (!$s.done -and $s.task.IsCompleted) {
                    $count = ($s.task.GetAwaiter()).GetResult()
                    if ($count -eq 0) { $s.done = $true }
                    elseif ($s.text.Length + $count -gt 65536) { $status = 'output_limit'; break pump }
                    else {
                        [void]$s.text.Append($s.buffer, 0, $count)
                        $s.task = $s.reader.ReadAsync($s.buffer, 0, $s.buffer.Length)
                    }
                }
            }
            if ($watch.Elapsed.TotalSeconds -ge $Seconds) { $status = 'timeout'; break }
            if ($process.HasExited -and $streams[0].done -and $streams[1].done) {
                $code = $process.ExitCode
                $stdout = $streams[0].text.ToString()
                $stderrLength = $streams[1].text.Length
                break
            }
            Start-Sleep -Milliseconds 10
        }
    } finally {
        if ($started -and !$process.HasExited) {
            try { $process.Kill() } catch { $status = 'termination_unconfirmed' }
            if (!$process.WaitForExit(5000)) { $status = 'termination_unconfirmed' }
        }
        $process.Dispose()
    }
    return [pscustomobject]@{status=$status;code=$code;stdout=$stdout;stderr_chars=$stderrLength}
}

function Assert-LibTest([string]$Text, [string]$Test, [bool]$Stress) {
    # Exact safe libtest and known native rows only. A panic or arbitrary
    # diagnostic line is never copied into the report directory.
    $prefix = "test $Test ..."
    $lines = @($Text -split '\r?\n' | Where-Object { $_ -cne '' })
    if ($lines.Count -lt 3 -or $lines[0] -cne 'running 1 test') { throw 'Missing exact single test start.' }
    $summaryPattern = '^test result: ok\. 1 passed; 0 failed; 0 ignored; 0 measured; [0-9]+ filtered out; finished in [0-9]+(\.[0-9]+)?s$'
    if ($lines[-1] -cnotmatch $summaryPattern) { throw 'Missing exact single test success.' }
    $fixedStress = 'owned_lifecycle_stress driver=hardware devices=4 resize_buffers=20 same_extent=12 zero_suspends=4 retired_arenas=20 stale_effect_refused=16 foreign_effect_refused=3 submissions=100 off=50 on=50 actual_draws=50 consumed_stamp_refused=100 pixels_state=verified owner_ref_counts=retired presentation=not_attempted'
    $adapterPattern = '^owned_lifecycle_stress_adapter driver=hardware device_ordinal=([1-4]) feature_level=(11_0|11_1) vendor_id=([0-9a-f]{4,8}) device_id=([0-9a-f]{4,8}) software=false$'
    $adapters = @()
    $named = 0
    $ok = 0
    $stressSummary = 0
    for ($i = 1; $i -lt $lines.Count - 1; $i++) {
        $line = $lines[$i]
        if ($line.StartsWith($prefix, [StringComparison]::Ordinal)) {
            $named++
            $line = $line.Substring($prefix.Length).TrimStart(' ')
        }
        if ($line -ceq '') { continue }
        if ($line -ceq 'ok') { $ok++; continue }
        if ($Stress -and $line -cmatch $adapterPattern) {
            $ordinal = [int]$Matches[1]
            $level = $Matches[2]
            $vendor = [Convert]::ToUInt32($Matches[3], 16)
            $device = [Convert]::ToUInt32($Matches[4], 16)
            if ($ordinal -ne $adapters.Count + 1 -or $vendor -eq 0 -or $device -eq 0 -or $stressSummary -ne 0) { throw 'Invalid actual ordered hardware adapter row.' }
            $adapters += [pscustomobject]@{ordinal=$ordinal;feature_level=$level;vendor_id=$vendor;device_id=$device}
            continue
        }
        if ($Stress -and $line -ceq $fixedStress -and $adapters.Count -eq 4) { $stressSummary++; continue }
        throw 'Unexpected nonclosed test output.'
    }
    if ($named -ne 1 -or $ok -ne 1 -or ($Stress -and ($adapters.Count -ne 4 -or $stressSummary -ne 1)) -or (!$Stress -and ($adapters.Count -ne 0 -or $stressSummary -ne 0))) { throw 'Incomplete actual native test witness.' }
    return [pscustomobject]@{adapters=$adapters}
}

function Assert-ResourceCsv([string]$Text) {
    # Exact closed raw native v1 report, not a local reimplementation of the
    # D3D11 test. Independently validate the emitted ordered matrix/role counts.
    $header = 'schema,scope,requested_driver,observed_software,adapter_flags,feature_level,vendor_id,device_id,options_hresult,constant_buffer_offsetting,constant_buffer_partial_update,clear_view,planned_cases,created_cases,required_baseline_verified,qualification_complete,run_stop,case,kind,format,role,required_baseline,expected_logical_bytes,probe0_format,probe0_required_bits,probe0_hresult,probe0_flags,probe1_format,probe1_required_bits,probe1_hresult,probe1_flags,probe2_format,probe2_required_bits,probe2_hresult,probe2_flags,advertised,arena_result,arena_hresult,actual_logical_bytes,actual_owned_native_refs,retired_owner_zero_refs'
    $lines = $Text -split '\r?\n'
    if ($lines.Count -ne 30 -or $lines[0] -cne $header -or $lines[29] -cne '') { throw 'Incomplete actual 28-row native qualification CSV.' }
    $formats = @('rgba8_unorm','rgba16_float','rgba32_float','r32_float','r32_uint','r16_float','rg16_float')
    $formatBytes = @(4,8,16,4,4,2,4)
    $roles = @('color','storage','color_storage')
    $depthFormats = @('d32_float','d24_unorm_s8_uint')
    $structured = @('read_only','read_write','append','counter')
    $meta = $null
    $created = 0
    $vendor = 0
    $device = 0
    $level = ''
    for ($i = 0; $i -lt 28; $i++) {
        $f = $lines[$i + 1].Split(',')
        if ($f.Count -ne 41 -or $f[0] -cne '1' -or $f[1] -cne 'owned_native_resource_creation_only' -or $f[2] -cne 'hardware' -or $f[3] -cne 'false' -or ((Read-UInt $f[4]) -band 2) -ne 0 -or $f[5] -cnotmatch '^(11_0|11_1)$' -or $f[8] -cne '0' -or $f[9] -cnotmatch '^(true|false)$' -or $f[10] -cnotmatch '^(true|false)$' -or $f[11] -cnotmatch '^(true|false)$' -or $f[12] -cne '28' -or $f[14] -cne 'true' -or $f[15] -cne 'true' -or $f[16] -cne 'complete' -or (Read-UInt $f[17]) -ne $i -or $f[40] -cne 'true') { throw 'Invalid hardware metadata/case completion.' }
        $currentMeta = $f[0..16] -join ','
        if ($null -eq $meta) {
            $meta = $currentMeta
            $vendor = Read-UInt $f[6]
            $device = Read-UInt $f[7]
            $level = $f[5]
            if ($vendor -eq 0 -or $device -eq 0) { throw 'Missing actual hardware PCI identifiers.' }
        } elseif ($currentMeta -cne $meta) { throw 'Native report metadata drift.' }
        $baseline = $i -in @(0,21,23,25)
        $baselineToken = if ($baseline) { 'true' } else { 'false' }
        $probeNames = @()
        $requiredBits = @()
        if ($i -lt 21) {
            $fi = [int][Math]::Floor($i / 3)
            $ri = $i % 3
            $kind = 'texture2d'; $format = $formats[$fi]; $role = $roles[$ri]; $bytes = 32 * $formatBytes[$fi]
            $refs = if ($ri -eq 2) { 4 } else { 3 }
            $bits = 0x20 -bor 0x100
            if ($ri -ne 1) { $bits = $bits -bor 0x4000 }
            if ($ri -ne 0) { $bits = $bits -bor 0x2000000 }
            $probeNames = @($format); $requiredBits = @($bits)
        } elseif ($i -lt 23) {
            $kind = 'depth2d'; $format = $depthFormats[$i - 21]; $role = 'depth_srv'; $bytes = 128; $refs = 3
            $probeNames = if ($i -eq 21) { @('r32_typeless','d32_float','r32_float') } else { @('r24g8_typeless','d24_unorm_s8_uint','r24_unorm_x8_typeless') }
            $requiredBits = @(0x20,0x10000,0x100)
        } elseif ($i -eq 23) {
            $kind = 'buffer'; $format = 'not_applicable'; $role = 'constants'; $bytes = 64; $refs = 1
        } else {
            $kind = 'structured_buffer'; $format = 'not_applicable'; $role = $structured[$i - 24]; $bytes = 256
            $refs = if ($i -eq 24) { 2 } else { 3 }
        }
        if ($f[18] -cne $kind -or $f[19] -cne $format -or $f[20] -cne $role -or $f[21] -cne $baselineToken -or (Read-UInt $f[22]) -ne $bytes) { throw 'Native planned case/shape/role mismatch.' }
        $all = $true
        for ($j = 0; $j -lt 3; $j++) {
            $k = 23 + 4 * $j
            if ($j -lt $probeNames.Count) {
                $required = Read-UInt $f[$k + 1]
                if ($f[$k] -cne $probeNames[$j] -or $required -ne $requiredBits[$j] -or $f[$k + 2] -cne '0') { throw 'Actual native format probe mismatch.' }
                $flags = Read-UInt $f[$k + 3]
                if (($flags -band $required) -ne $required) { $all = $false }
            } elseif (($f[$k..($k + 3)] -join '') -cne '') { throw 'Unexpected probe on absent format.' }
        }
        $advertised = if ($probeNames.Count -eq 0) { 'not_applicable' } elseif ($all) { 'all_required_bits' } else { 'missing_required_bits' }
        if ($f[35] -cne $advertised -or $f[37] -cne '') { throw 'Native advertised mask or unexpected HRESULT mismatch.' }
        if ($f[36] -ceq 'created_verified') {
            if (!$all -or (Read-UInt $f[38]) -ne $bytes -or (Read-UInt $f[39]) -ne $refs) { throw 'Actual native creation witness mismatch.' }
            $created++
        } elseif ($f[36] -ceq 'arena_unsupported_format') {
            if ($baseline -or $advertised -cne 'missing_required_bits' -or $f[38] -cne '' -or $f[39] -cne '') { throw 'Invalid optional unsupported native case.' }
        } else { throw 'Native qualification is incomplete or failed.' }
    }
    if ((Read-UInt (($meta.Split(','))[13])) -ne $created -or $created -lt 4) { throw 'Native actual creation count mismatch.' }
    return [pscustomobject]@{vendor_id=$vendor;device_id=$device;feature_level=$level;created=$created;planned=28}
}

$stageName = 'bundle'
$output = $null
$admitted = $null
$stages = @()
$lastChild = $null
$nativeDirectory = $null
$physicalBundle = $null
$physicalParent = $null
$physicalOutput = $null
$expectedOutput = $null
try {
    if ($PSScriptRoot -cnotmatch '^[A-Za-z]:\\' -or ([IO.DriveInfo]::new([IO.Path]::GetPathRoot($PSScriptRoot))).DriveType -ne [IO.DriveType]::Fixed) { throw 'Qualification bundle must be on a local fixed drive.' }
    $bundle = (Get-PlainDirectory $PSScriptRoot).FullName
    $nativeDirectory = New-DirectoryInterop
    $physicalBundle = Open-PlainPhysicalDirectory $nativeDirectory $bundle
    Confirm-PhysicalDirectory $nativeDirectory $physicalBundle
    $admitted = Read-Bundle $bundle
    Confirm-PhysicalDirectory $nativeDirectory $physicalBundle
    $stageName = 'output_directory'
    if ($OutputDirectory -cnotmatch '^[A-Za-z]:\\[^:]+$' -or [IO.Path]::GetFullPath($OutputDirectory) -ine $OutputDirectory -or $OutputDirectory.EndsWith('\') -or $OutputDirectory.StartsWith($bundle + '\', [StringComparison]::OrdinalIgnoreCase)) { throw 'Choose a new canonical local absolute output directory outside the bundle.' }
    if ($OutputDirectory -match '[\[\]*?]' -or ([IO.DriveInfo]::new([IO.Path]::GetPathRoot($OutputDirectory))).DriveType -ne [IO.DriveType]::Fixed -or (Test-Path -LiteralPath $OutputDirectory)) { throw 'Output must be an ordinary local fixed-drive path without wildcard characters.' }
    $leaf = [IO.Path]::GetFileName($OutputDirectory)
    if ([string]::IsNullOrWhiteSpace($leaf) -or $leaf.EndsWith('.') -or $leaf.EndsWith(' ') -or $leaf.IndexOfAny([IO.Path]::GetInvalidFileNameChars()) -ge 0 -or $leaf -match '^(CON|PRN|AUX|NUL|CONIN\$|CONOUT\$|CLOCK\$|COM[1-9\u00b9\u00b2\u00b3]|LPT[1-9\u00b9\u00b2\u00b3])(\.|$)') { throw 'Ambiguous output directory leaf.' }
    $physicalParent = Open-PlainPhysicalDirectory $nativeDirectory ([IO.Path]::GetDirectoryName($OutputDirectory))
    Confirm-PhysicalDirectory $nativeDirectory $physicalBundle
    Confirm-PhysicalDirectory $nativeDirectory $physicalParent
    $expectedOutput = $physicalParent.canonical + '\' + $leaf
    if ($physicalParent.identity -ceq $physicalBundle.identity -or (In-PhysicalDirectory $physicalParent.canonical $physicalBundle.canonical) -or (In-PhysicalDirectory $expectedOutput $physicalBundle.canonical) -or (In-PhysicalDirectory $physicalBundle.canonical $expectedOutput)) { throw 'Output parent or destination intersects the physical bundle.' }
    # Create once on the verified volume-GUID path, not through a remappable
    # DOS drive or short alias. Existing target is a native refusal, not reuse.
    if (!$nativeDirectory.GetMethod('CreateDirectoryW').Invoke($null, [object[]]@($expectedOutput,[IntPtr]::Zero))) { throw 'Exact physical output directory creation failed.' }
    $physicalOutput = Open-NativeDirectory $nativeDirectory $expectedOutput
    $physicalOutput.path = $OutputDirectory
    Confirm-RunDirectories $nativeDirectory $physicalBundle $physicalParent $physicalOutput $expectedOutput
    # Only now can any report write or child execution occur. A failed
    # qualification leaves the new directory untouched; never remove a path.
    $output = $OutputDirectory
    # Explicit, fixed native test subjects. No --include-ignored, arbitrary
    # test name, driver, command, input path, retry, or test-binary search.
    $runs = @(
        @{name='owned_lifecycle';test='stress::actual_owned_hardware_repeated_resize_recipe_switch_and_retirement_stress';seconds=150},
        @{name='pass_state';test='hardware_graphics_state_restoration';seconds=120},
        @{name='post_state';test='hardware_fl11_1_state_and_high_uav_slot';seconds=120}
    )
    $stressAdapters = @()
    foreach ($run in $runs) {
        $stageName = $run.name
        Confirm-RunDirectories $nativeDirectory $physicalBundle $physicalParent $physicalOutput $expectedOutput
        $file = Join-Path $bundle ($run.name + '.exe')
        if ((Get-Sha $file) -cne $admitted.entries[$run.name + '.exe']) { throw 'Selected binary changed.' }
        Confirm-RunDirectories $nativeDirectory $physicalBundle $physicalParent $physicalOutput $expectedOutput
        $lastChild = Invoke-OwnedChild $file ("--ignored --exact " + $run.test + ' --nocapture --test-threads=1') $output $run.seconds
        if ($lastChild.status -cne 'exited' -or $lastChild.code -ne 0) { throw 'Actual hardware child did not complete successfully.' }
        $isStress = $run.name -ceq 'owned_lifecycle'
        $checked = Assert-LibTest $lastChild.stdout $run.test $isStress
        if ($isStress) { $stressAdapters = @($checked.adapters) }
        Confirm-RunDirectories $nativeDirectory $physicalBundle $physicalParent $physicalOutput $expectedOutput
        Write-NewText $output ($run.name + '.txt') $lastChild.stdout
        $stages += [pscustomobject]@{stage=$run.name;result='actual_single_test_pass';stderr_chars=$lastChild.stderr_chars}
        $lastChild = $null
    }
    $stageName = 'resource_qualification'
    Confirm-RunDirectories $nativeDirectory $physicalBundle $physicalParent $physicalOutput $expectedOutput
    $file = Join-Path $bundle 'owned_resource_qualification.exe'
    if ((Get-Sha $file) -cne $admitted.entries['owned_resource_qualification.exe']) { throw 'Selected qualification binary changed.' }
    Confirm-RunDirectories $nativeDirectory $physicalBundle $physicalParent $physicalOutput $expectedOutput
    $lastChild = Invoke-OwnedChild $file '--hardware' $output 60
    if ($lastChild.status -cne 'exited' -or $lastChild.code -ne 0) { throw 'Actual hardware resource qualification refused or incomplete.' }
    $matrix = Assert-ResourceCsv $lastChild.stdout
    Confirm-RunDirectories $nativeDirectory $physicalBundle $physicalParent $physicalOutput $expectedOutput
    Write-NewText $output 'owned_resource_qualification.csv' $lastChild.stdout
    if (@($stressAdapters | Where-Object { $_.vendor_id -ne $matrix.vendor_id -or $_.device_id -ne $matrix.device_id }).Count -ne 0) { throw 'Hardware adapter witnesses differ between stress and resource qualification.' }
    $stages += [pscustomobject]@{stage=$stageName;result='actual_matrix_complete';stderr_chars=$lastChild.stderr_chars}
    $lastChild = $null
    $stageName = 'bundle_postflight'
    Confirm-RunDirectories $nativeDirectory $physicalBundle $physicalParent $physicalOutput $expectedOutput
    $after = Read-Bundle $bundle
    if ($after.manifest -cne $admitted.manifest) { throw 'Bundle manifest drift.' }
    $receipt = [ordered]@{
        schema='gge.owned.hardware.qualification.local.v1'
        result='completed_local_hardware_candidate'
        source_commit=$admitted.commit; source_tree=$admitted.tree; cargo_lock_sha256=$admitted.lock; manifest_sha256=$admitted.manifest
        utc=[DateTime]::UtcNow.ToString('o')
        stages=$stages; stress_adapters=$stressAdapters; resource_matrix=$matrix
        state_tests_adapter_ids='not_reported'
        scope='owned_synthetic_no_game_no_present_no_fps_no_vram_or_leak_claim'
    }
    $stageName = 'receipt'
    Confirm-RunDirectories $nativeDirectory $physicalBundle $physicalParent $physicalOutput $expectedOutput
    Write-NewText $output 'summary.json' (($receipt | ConvertTo-Json -Depth 8) + $lf)
    Write-Output 'Owned hardware qualification local candidate complete. Review private receipts before sharing; no GTA/release/DoD acceptance asserted.'
    exit 0
} catch {
    # Unknown panic/driver output or system path stays in memory; no arbitrary
    # stderr, exception text, machine identifiers, path or environment in logs.
    if ($null -ne $output -and $null -ne $admitted) {
        try {
            $reason = if ($null -ne $lastChild -and $lastChild.status -cne 'exited') { $lastChild.status } else { 'refused_or_invalid_receipt' }
            $failure = [ordered]@{
                schema='gge.owned.hardware.qualification.local.v1'; result='not_qualified'; failed_stage=$stageName; reason=$reason
                source_commit=$admitted.commit; source_tree=$admitted.tree; cargo_lock_sha256=$admitted.lock; manifest_sha256=$admitted.manifest
                utc=[DateTime]::UtcNow.ToString('o'); completed_stages=$stages
                child_exit=if ($null -ne $lastChild) { $lastChild.code } else { $null }
                scope='no_positive_hardware_acceptance'
            }
            Confirm-RunDirectories $nativeDirectory $physicalBundle $physicalParent $physicalOutput $expectedOutput
            Write-NewText $output 'summary.json' (($failure | ConvertTo-Json -Depth 8) + $lf)
        } catch { Write-Output 'Failure receipt could not be written safely.' }
    }
    Write-Output "Owned hardware qualification stopped at $stageName. No positive acceptance; no retry."
    exit 1
} finally {
    # No path-based deletion or cleanup, including failed newly made output.
    foreach ($held in @($physicalOutput,$physicalParent,$physicalBundle)) {
        if ($null -ne $held) { $held.handle.Dispose() }
    }
}
