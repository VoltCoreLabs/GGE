# Strict hosted-Windows end-to-end UIA smoke for the built Manager and its owned WARP IPC peer.
# This is intentionally separate from native-smoke.ps1 (the required no-peer receipt).
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$ManagerExe,
    [Parameter(Mandatory)][string]$HarnessExe,
    [switch]$InstalledManager
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if ($env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:RUNNER_OS -cne 'Windows') {
    throw 'Owned live UIA smoke may run only on a GitHub-hosted Windows Actions runner.'
}
if ([string]::IsNullOrWhiteSpace($env:GITHUB_WORKSPACE) -or [string]::IsNullOrWhiteSpace($env:RUNNER_TEMP)) { throw 'Required hosted workspace/temp path unavailable.' }
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
. (Join-Path $PSScriptRoot '../../../scripts/owned-native-uia.ps1')
$release = Get-Item -LiteralPath (Join-Path $env:GITHUB_WORKSPACE 'target/x86_64-pc-windows-msvc/release')
if (!$release.PSIsContainer -or ($release.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw 'Expected an ordinary release directory.' }
function Get-BuiltBinary([string]$path,[string]$expectedName) {
    $item = Get-Item -LiteralPath $path
    if ($item.PSIsContainer -or $item.Name -cne $expectedName -or $item.Length -le 0 -or
        $item.Directory.FullName -ine $release.FullName -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
        throw "Expected exact built release binary $expectedName in the hosted workspace."
    }
    return $item
}
$builtManager=Get-BuiltBinary (Join-Path $release.FullName 'gge-manager.exe') 'gge-manager.exe'
if($InstalledManager){
    $local=[Environment]::GetFolderPath([Environment+SpecialFolder]::LocalApplicationData)
    $expected=Join-Path $local 'VoltCoreLabs.GGE.NativeSetup/Manager/gge-manager.exe'
    $managerBinary=Get-Item -LiteralPath $ManagerExe
    if($managerBinary.PSIsContainer -or $managerBinary.FullName -ine [IO.Path]::GetFullPath($expected) -or ($managerBinary.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0 -or
       (Get-FileHash -LiteralPath $managerBinary.FullName -Algorithm SHA256).Hash -cne (Get-FileHash -LiteralPath $builtManager.FullName -Algorithm SHA256).Hash){throw 'Expected exact owned installed Manager with built executable hash.'}
}else{$managerBinary = Get-BuiltBinary $ManagerExe 'gge-manager.exe'}
$peerBinary = Get-BuiltBinary $HarnessExe 'gge-test-harness.exe'
$managerHash = (Get-FileHash -LiteralPath $managerBinary.FullName -Algorithm SHA256).Hash
$peerHash = (Get-FileHash -LiteralPath $peerBinary.FullName -Algorithm SHA256).Hash
$versionMatch=[regex]::Match((Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot '../Cargo.toml')),'(?m)^version = "(?<v>[0-9]+\.[0-9]+\.[0-9]+)"$')
if(!$versionMatch.Success){throw 'Manager Cargo package version missing.'}
$version=$versionMatch.Groups['v'].Value
if($managerBinary.VersionInfo.ProductName -cne 'GGE Manager' -or $managerBinary.VersionInfo.ProductVersion -cne "$version.0"){throw 'Native Manager PE identity/version mismatch.'}
$temp = Get-Item -LiteralPath $env:RUNNER_TEMP
if (!$temp.PSIsContainer -or ($temp.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw 'Expected an ordinary hosted temp directory.' }
$work = [IO.Path]::GetFullPath((Join-Path $temp.FullName ('gge-live-smoke-' + [guid]::NewGuid().ToString('N'))))
if ([IO.Path]::GetDirectoryName($work) -ine $temp.FullName.TrimEnd('\') -or (Test-Path -LiteralPath $work)) { throw 'Non-fresh smoke temp root.' }
[void][IO.Directory]::CreateDirectory($work)
$peerOut = Join-Path $work 'peer.stdout.txt'
$peerErr = Join-Path $work 'peer.stderr.txt'
$manager = $null
$peer = $null
$startupLog=$null
$smokeFailed=$false
$group = [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ControlTypeProperty,[Windows.Automation.ControlType]::Group)
$button = [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ControlTypeProperty,[Windows.Automation.ControlType]::Button)
$desc = [Windows.Automation.TreeScope]::Descendants
$locales = @(
    [pscustomobject]@{Tag='ru'; Title='Нативный стенд GGE'; Offline='Движок не подключён'; Connect='Подключиться к стенду'; Reset='Сбросить эффект на стенде'; Disconnect='Отключиться от стенда'; Disconnected='Нет соединения со стендом.'; Connected='Состояние стенда прочитано.'; Acknowledged='Запрос конфигурации подтверждён стендом; игровые эффекты не применены.'; Session='Сессия стенда'; Revision='Ревизия runtime'; Ack='Последнее подтверждение'; Operation='Сброс эффекта (G01)'; Request='ID запроса'; Expected='Ожидалась ревизия'; Frame='Кадр ACK'; Applied='Игровые эффекты применены'; No='Нет'; Metrics='Наблюдения собственного стенда / Запросы и доступность'; ReadGpu='Прочитать GPU-тайминг'; GpuNotRead='Не запрошено.'; GpuUnavailable='Тайминг недоступен.'; HistoryEmpty='Калиброванные кадры: 0 · Чтения: 0'; HistoryOne='Калиброванные кадры: 0 · Чтения: 1'; ReadFrame='Кадр чтения'; ObservationUnavailable='Наблюдение недоступно'},
    [pscustomobject]@{Tag='en'; Title='GGE native lab'; Offline='Engine disconnected'; Connect='Connect to lab'; Reset='Reset effect in lab'; Disconnect='Disconnect from lab'; Disconnected='No lab connection.'; Connected='Lab state loaded.'; Acknowledged='Configuration intent acknowledged by the lab; game effects are not applied.'; Session='Lab session'; Revision='Runtime revision'; Ack='Last acknowledgement'; Operation='Effect reset (G01)'; Request='Request ID'; Expected='Expected revision'; Frame='ACK frame'; Applied='Game effects applied'; No='No'; Metrics='Owned-lab observations / Intent and availability'; ReadGpu='Read GPU timing'; GpuNotRead='Not read.'; GpuUnavailable='Timing unavailable.'; HistoryEmpty='Calibrated frames: 0 · Reads: 0'; HistoryOne='Calibrated frames: 0 · Reads: 1'; ReadFrame='Read frame'; ObservationUnavailable='Observation unavailable'}
)
$diag = @{Polls=0; Document=$false; MaxRoots=0; Stale=0}
function Assert-OwnProcess($process,$binary) {
    Assert-GgeUiaProcess $process $binary.FullName
}
function Stop-OwnProcess($process,$binary) {
    Stop-GgeUiaProcess $process $binary.FullName
}
function Wait-PeerReady {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $expected = 'GGE IPC owned laboratory ready: driver=warp scope=owned_harness effects_applied=false; Ctrl+C to stop'
    do {
        Assert-OwnProcess $peer $peerBinary
        if (Test-Path -LiteralPath $peerOut) {
            $log = Get-Item -LiteralPath $peerOut
            if ($log.Length -gt 32768 -or ($log.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {throw 'Unexpected peer readiness output.'}
            $lines = @(Get-Content -LiteralPath $peerOut -ErrorAction SilentlyContinue)
            if ($lines -ccontains $expected) {return}
        }
        Start-Sleep -Milliseconds 125
    } while ($timer.Elapsed.TotalSeconds -lt 20)
    throw 'Exact owned WARP IPC peer readiness was not observed.'
}
function NameCondition([string]$name) {
    return [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::NameProperty,$name)
}
function IdCondition([string]$id) {
    return [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::AutomationIdProperty,$id)
}
function Has-Name($doc,[string]$id,[string]$name) {
    $matches=$doc.FindAll($desc,[Windows.Automation.AndCondition]::new([Windows.Automation.Condition[]]@((IdCondition $id),(NameCondition $name))))
    if($matches.Count -gt 1){throw "Ambiguous native GPUI label: $id"}
    return $matches.Count -eq 1
}
function Find-Button($doc,[string]$id,[string]$name) {
    $condition = [Windows.Automation.AndCondition]::new([Windows.Automation.Condition[]]@((IdCondition $id),(NameCondition $name),$button))
    $matches = $doc.FindAll($desc,$condition)
    if ($matches.Count -gt 1) {throw "Ambiguous owned lab button: $name"}
    if ($matches.Count -eq 1) {return $matches[0]}
    return $null
}
function Positive-U64([string]$value) {
    if ($value -cnotmatch '^[1-9][0-9]{0,19}$') {return $false}
    $number = [UInt64]0
    return [UInt64]::TryParse($value,[Globalization.NumberStyles]::None,[Globalization.CultureInfo]::InvariantCulture,[ref]$number) -and $number -gt 0
}
function Read-ReceiptGroups($doc,$locale) {
    # The actual visible receipt paragraphs expose the same exact strings as UIA group Names.
    # Inspect only these two known prefixes within this owned Document, never merge roots.
    $groups = $doc.FindAll($desc,$group)
    if ($groups.Count -gt 512) {throw 'Unexpected owned UIA group count.'}
    $current=@(); $ack=@()
    foreach ($g in $groups) {
        $name = $g.Current.Name
        if ([string]::IsNullOrEmpty($name)) {continue}
        if ($g.Current.AutomationId -ceq 'lab-session' -and $name.StartsWith($locale.Session + ': ',[StringComparison]::Ordinal)) {$current += $name}
        if ($g.Current.AutomationId -ceq 'lab-ack' -and $name.StartsWith($locale.Ack + ': ',[StringComparison]::Ordinal)) {$ack += $name}
    }
    if ($current.Count -gt 1 -or $ack.Count -gt 1) {throw 'Ambiguous runtime receipts in one owned Document.'}
    return [pscustomobject]@{Current=$current; Ack=$ack}
}
function Find-PhaseView([string]$phase,[long]$windowId,[string]$localeTag,[string]$epoch) {
    $roots=@(Get-OwnedUiaRoots $manager $managerBinary.FullName $windowId)
    $diag.Polls++
    $diag.MaxRoots=[Math]::Max([int]$diag.MaxRoots,$roots.Count)
    $valid = @()
    foreach ($candidate in $roots) {
        try {
            $hwnd=$candidate.Hwnd
            $doc=Find-OwnedDocument $candidate.Root 'manager-main'
            if($null -ne $doc) {
                $diag.Document=$true
                foreach ($locale in $locales) {
                    if ($localeTag -and $locale.Tag -cne $localeTag) {continue}
                    if (!(Has-Name $doc 'manager-version' $version) -or !(Has-Name $doc 'engine-status' $locale.Offline) -or !(Has-Name $doc 'lab-title' $locale.Title)) {continue}
                    $rows=Read-ReceiptGroups $doc $locale
                    $wantedStatus = switch ($phase) {'initial' {$locale.Disconnected} 'connected' {$locale.Connected} 'gpu-open' {$locale.Connected} 'gpu-read' {$locale.Connected} 'gpu-observed' {$locale.Connected} 'ack' {$locale.Acknowledged} 'disconnected' {$locale.Disconnected} default {throw 'Invalid smoke phase.'}}
                    if (!(Has-Name $doc 'lab-status' $wantedStatus)) {continue}
                    $sessionValue=''; $requestValue=''; $frameValue=''; $gpuFrame=''
                    if ($phase -eq 'initial' -or $phase -eq 'disconnected') {
                        if ($rows.Current.Count -ne 0 -or $rows.Ack.Count -ne 0) {continue}
                        if ($phase -eq 'disconnected' -and $null -ne (Find-Button $doc 'lab-reset' $locale.Reset)) {continue}
                        $next=Find-Button $doc 'lab-connect' $locale.Connect
                    } else {
                        if ($rows.Current.Count -ne 1) {continue}
                        $sessionPattern='^' + [regex]::Escape($locale.Session) + ': (?<session>[0-9a-f]{32}) · ' + [regex]::Escape($locale.Revision) + ': (?<revision>0|[1-9][0-9]{0,19})$'
                        $current=[regex]::Match($rows.Current[0],$sessionPattern,[Text.RegularExpressions.RegexOptions]::CultureInvariant)
                        if (!$current.Success -or $current.Groups['session'].Value -ceq ('0' * 32)) {continue}
                        $sessionValue=$current.Groups['session'].Value
                        if ($phase -cin @('connected','gpu-open','gpu-read','gpu-observed')) {
                            if ($current.Groups['revision'].Value -cne '0' -or $rows.Ack.Count -ne 0) {continue}
                            if ($epoch -and $sessionValue -cne $epoch) {continue}
                            $next=Find-Button $doc 'lab-reset' $locale.Reset
                            if ($phase -ceq 'gpu-open') {
                                $next=Find-Button $doc 'lab-metrics' $locale.Metrics
                            } elseif ($phase -ceq 'gpu-read') {
                                if (!(Has-Name $doc 'lab-gpu-timing-status' $locale.GpuNotRead) -or
                                    !(Has-Name $doc 'lab-gpu-history-count' $locale.HistoryEmpty) -or
                                    $doc.FindAll($desc,(IdCondition 'lab-gpu-history-read-0')).Count -ne 0) {continue}
                                $next=Find-Button $doc 'lab-read-gpu-timing' $locale.ReadGpu
                            } elseif ($phase -ceq 'gpu-observed') {
                                if (!(Has-Name $doc 'lab-gpu-timing-status' $locale.GpuUnavailable) -or
                                    !(Has-Name $doc 'lab-gpu-history-count' $locale.HistoryOne)) {continue}
                                $readRows=$doc.FindAll($desc,(IdCondition 'lab-gpu-history-read-0'))
                                if ($readRows.Count -gt 1) {throw 'Ambiguous GPU history observation.'}
                                if ($readRows.Count -ne 1 -or $readRows[0].Current.ProcessId -ne $manager.Id) {continue}
                                $readPattern='^' + [regex]::Escape($locale.ReadFrame + ': ') + '(?<frame>[1-9][0-9]{0,19})' + [regex]::Escape(' · ' + $locale.ObservationUnavailable) + '$'
                                $readReceipt=[regex]::Match($readRows[0].Current.Name,$readPattern,[Text.RegularExpressions.RegexOptions]::CultureInvariant)
                                if (!$readReceipt.Success -or !(Positive-U64 $readReceipt.Groups['frame'].Value) -or
                                    $doc.FindAll($desc,(IdCondition 'lab-gpu-calibrated')).Count -ne 0 -or
                                    $doc.FindAll($desc,(IdCondition 'lab-gpu-history-read-1')).Count -ne 0) {continue}
                                $gpuFrame=$readReceipt.Groups['frame'].Value
                            }
                        } else {
                            if ($sessionValue -cne $epoch -or $current.Groups['revision'].Value -cne '1' -or $rows.Ack.Count -ne 1) {continue}
                            $ackPattern='^' + [regex]::Escape($locale.Ack + ': ' + $locale.Operation + ' · ' + $locale.Request + ': ') + '(?<request>[1-9][0-9]{0,19})' + [regex]::Escape(' · ' + $locale.Expected + ': 0 · ' + $locale.Revision + ': 1 · ' + $locale.Frame + ': ') + '(?<frame>[1-9][0-9]{0,19})' + [regex]::Escape(' · ' + $locale.Applied + ': ' + $locale.No) + '$'
                            $receipt=[regex]::Match($rows.Ack[0],$ackPattern,[Text.RegularExpressions.RegexOptions]::CultureInvariant)
                            if (!$receipt.Success) {continue}
                            $requestValue=$receipt.Groups['request'].Value; $frameValue=$receipt.Groups['frame'].Value
                            if (!(Positive-U64 $requestValue) -or !(Positive-U64 $frameValue)) {continue}
                            if (!(Has-Name $doc 'lab-gpu-timing-status' $locale.GpuNotRead) -or
                                !(Has-Name $doc 'lab-gpu-history-count' $locale.HistoryEmpty) -or
                                $doc.FindAll($desc,(IdCondition 'lab-gpu-history-read-0')).Count -ne 0) {continue}
                            $next=Find-Button $doc 'lab-disconnect' $locale.Disconnect
                        }
                    }
                    if ($null -eq $next -or !$next.Current.IsEnabled -or $next.Current.ProcessId -ne $manager.Id) {continue}
                    $valid += [pscustomobject]@{Hwnd=$hwnd; Locale=$locale.Tag; Session=$sessionValue; Request=$requestValue; Frame=$frameValue; GpuFrame=$gpuFrame; Button=$next}
                }
            }
        } catch [Windows.Automation.ElementNotAvailableException] { $diag.Stale++ }
    }
    if ($valid.Count -gt 1) {throw 'Ambiguous valid owned Manager Documents; refuse to select one arbitrarily.'}
    if ($valid.Count -eq 1) {return $valid[0]}
    return $null
}
function Wait-Phase([string]$phase,[int]$seconds,[long]$windowId=0,[string]$localeTag='', [string]$epoch='') {
    $timer=[Diagnostics.Stopwatch]::StartNew()
    do {
        Assert-OwnProcess $manager $managerBinary
        Assert-OwnProcess $peer $peerBinary
        $view=Find-PhaseView $phase $windowId $localeTag $epoch
        if ($null -ne $view) {return $view}
        Start-Sleep -Milliseconds 150
    } while ($timer.Elapsed.TotalSeconds -lt $seconds)
    Show-OwnedUiaFailure $manager $managerBinary.FullName $windowId "manager-main phase=$phase"
    throw "Owned live UIA phase '$phase' not proven; elapsedMs=$($timer.ElapsedMilliseconds) polls=$($diag.Polls) documentSeen=$($diag.Document) maxOwnedRoots=$($diag.MaxRoots) staleElements=$($diag.Stale). No retry, optional skip, or game claim."
}
function Invoke-Once($view,[string]$action) {
    Assert-OwnProcess $manager $managerBinary
    Assert-OwnProcess $peer $peerBinary
    if(![GgeOwnedNativeWindows]::Owns([IntPtr]$view.Hwnd,[uint32]$manager.Id) -or
       ![GgeOwnedNativeWindows]::IsWindowVisible([IntPtr]$view.Hwnd) -or $view.Button.Current.ProcessId -ne $manager.Id -or
       !$view.Button.Current.IsEnabled){throw "Owned $action button authority changed."}
    # No global focus, synthetic keyboard/mouse events or coordinate clicks. A stale/failed
    # Invoke is a strict failure, never an excuse to submit the mutation a second time.
    $pattern=$view.Button.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern)
    if ($null -eq $pattern) {throw "InvokePattern unavailable for owned $action button."}
    $pattern.Invoke()
}
try {
    $peer=Start-Process -FilePath $peerBinary.FullName -ArgumentList @('--ipc-owned','--warp') -PassThru -WindowStyle Hidden -RedirectStandardOutput $peerOut -RedirectStandardError $peerErr
    Assert-OwnProcess $peer $peerBinary
    Wait-PeerReady
    # No local preset commands or game discovery are invoked. Native GUI requires no browser profile.
    $startupLog=New-GgeUiaStartupLog $work
    $manager=Start-Process -FilePath $managerBinary.FullName -PassThru -WindowStyle Normal -RedirectStandardError $startupLog.Stderr
    Assert-OwnProcess $manager $managerBinary
    $initial=Wait-Phase 'initial' 30
    Invoke-Once $initial 'Connect'
    $connected=Wait-Phase 'connected' 35 $initial.Hwnd $initial.Locale
    $gpuOpen=Wait-Phase 'gpu-open' 10 $initial.Hwnd $initial.Locale $connected.Session
    Invoke-Once $gpuOpen 'Open owned observations'
    $gpuRead=Wait-Phase 'gpu-read' 10 $initial.Hwnd $initial.Locale $connected.Session
    Invoke-Once $gpuRead 'Read GPU timing'
    $gpuObserved=Wait-Phase 'gpu-observed' 25 $initial.Hwnd $initial.Locale $connected.Session
    Invoke-Once $gpuObserved 'Reset G01'
    $acknowledged=Wait-Phase 'ack' 25 $initial.Hwnd $initial.Locale $connected.Session
    if ([UInt64]$acknowledged.Frame -le [UInt64]$gpuObserved.GpuFrame) {throw 'Reset ACK did not follow the observed GPU read frame.'}
    Invoke-Once $acknowledged 'Disconnect'
    [void](Wait-Phase 'disconnected' 10 $initial.Hwnd $initial.Locale)
    if ((Get-FileHash -LiteralPath $managerBinary.FullName -Algorithm SHA256).Hash -cne $managerHash -or
        (Get-FileHash -LiteralPath $peerBinary.FullName -Algorithm SHA256).Hash -cne $peerHash) {throw 'Built executable changed during smoke.'}
    Write-Output "PASS owned live native GPUI Manager UIA: driver=warp scope=owned_harness locale=$($initial.Locale) connect=1 reset=1 resetEffect=G01 disconnect=1 session=$($connected.Session) expectedRevision=0 runtimeRevision=1 requestId=$($acknowledged.Request) frameId=$($acknowledged.Frame) effectsApplied=false disconnected=true gameDisconnected=true localPresetInvokes=0 installedManager=$($InstalledManager.IsPresent) documentSeen=$($diag.Document) polls=$($diag.Polls) managerSha256=$managerHash harnessSha256=$peerHash gpuRead=1 gpuReadFrame=$($gpuObserved.GpuFrame) gpuReadUnavailable=true gpuCalibrated=0 gpuHistoryReset=true"
} catch {
    $smokeFailed=$true
    Show-GgeUiaStartupLog $startupLog
    throw
} finally {
    try{
        # Keep cleanup separate: even if one owned child fails to stop, try only the other
        # explicitly started child. Do not query or kill arbitrary processes/launcher names.
        try {Stop-OwnProcess $manager $managerBinary} finally {Stop-OwnProcess $peer $peerBinary}
        Remove-GgeUiaStartupLog $startupLog
        $actual=Get-Item -LiteralPath $work -ErrorAction SilentlyContinue
        if ($null -ne $actual -and $actual.PSIsContainer -and $actual.FullName -ceq $work -and $actual.Parent.FullName -ieq $temp.FullName.TrimEnd('\') -and ($actual.Attributes -band [IO.FileAttributes]::ReparsePoint) -eq 0) {
            for ($i=0; $i -lt 6; $i++) {
                try {Remove-Item -LiteralPath $actual.FullName -Recurse -Force -ErrorAction Stop;break}
                catch {if ($i -eq 5) {Write-Warning 'Only the unique live smoke temp root was busy and left in place.'};Start-Sleep -Milliseconds 300}
            }
        }
    }catch{
        if(!$smokeFailed){throw}
        Write-Warning "Owned live smoke cleanup refused: $($_.Exception.GetType().FullName). Original proof failure retained."
    }
}
