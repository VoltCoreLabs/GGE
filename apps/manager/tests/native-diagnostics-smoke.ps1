# Separate strict hosted-only advanced diagnostics witness. Keep the existing no-peer/live gates unchanged.
# All UIA actions are on the same owned Manager document; only explicit clipboard export.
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
$work = [IO.Path]::GetFullPath((Join-Path $temp.FullName ('gge-diagnostics-smoke-' + [guid]::NewGuid().ToString('N'))))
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
    [pscustomobject]@{Tag='ru'; Title='Нативный стенд GGE'; Offline='Движок не подключён'; Connect='Подключиться к стенду'; Reset='Сбросить эффект на стенде'; Disconnect='Отключиться от стенда'; Disconnected='Нет соединения со стендом.'; Connected='Состояние стенда прочитано.'; Acknowledged='Запрос конфигурации подтверждён стендом; игровые эффекты не применены.'; Session='Сессия стенда'; Revision='Ревизия runtime'; Ack='Последнее подтверждение'; Operation='Сброс эффекта (G01)'; Request='ID запроса'; Expected='Ожидалась ревизия'; Frame='Кадр ACK'; Applied='Игровые эффекты применены'; No='Нет'},
    [pscustomobject]@{Tag='en'; Title='GGE native lab'; Offline='Engine disconnected'; Connect='Connect to lab'; Reset='Reset effect in lab'; Disconnect='Disconnect from lab'; Disconnected='No lab connection.'; Connected='Lab state loaded.'; Acknowledged='Configuration intent acknowledged by the lab; game effects are not applied.'; Session='Lab session'; Revision='Runtime revision'; Ack='Last acknowledgement'; Operation='Effect reset (G01)'; Request='Request ID'; Expected='Expected revision'; Frame='ACK frame'; Applied='Game effects applied'; No='No'}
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
function Assert-SupportPreviewRefused($view){
    $label=if($view.Locale -eq 'ru'){'Просмотреть очищенный JSON поддержки (только чтение)'}else{'Preview redacted support JSON (read only)'}
    $preview=Find-Button $view.Doc 'offline-support-preview' $label
    if($null -eq $preview -or $preview.Current.ProcessId -ne $manager.Id -or $preview.Current.IsEnabled -or
       $view.Doc.FindAll($desc,(IdCondition 'offline-support-preview-json')).Count -ne 0 -or
       $view.Doc.FindAll($desc,(IdCondition 'offline-support-preview-close')).Count -ne 0){throw 'Unavailable offline support retained preview authority or bytes.'}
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
                    $wantedStatus = switch ($phase) {'initial' {$locale.Disconnected} 'connected' {$locale.Connected} 'ack' {$locale.Acknowledged} 'disconnected' {$locale.Disconnected} default {throw 'Invalid smoke phase.'}}
                    if (!(Has-Name $doc 'lab-status' $wantedStatus)) {continue}
                    $sessionValue=''; $requestValue=''; $frameValue=''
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
                        if ($phase -eq 'connected') {
                            if ($current.Groups['revision'].Value -cne '0' -or $rows.Ack.Count -ne 0) {continue}
                            $next=Find-Button $doc 'lab-reset' $locale.Reset
                        } else {
                            if ($sessionValue -cne $epoch -or $current.Groups['revision'].Value -cne '1' -or $rows.Ack.Count -ne 1) {continue}
                            $ackPattern='^' + [regex]::Escape($locale.Ack + ': ' + $locale.Operation + ' · ' + $locale.Request + ': ') + '(?<request>[1-9][0-9]{0,19})' + [regex]::Escape(' · ' + $locale.Expected + ': 0 · ' + $locale.Revision + ': 1 · ' + $locale.Frame + ': ') + '(?<frame>[1-9][0-9]{0,19})' + [regex]::Escape(' · ' + $locale.Applied + ': ' + $locale.No) + '$'
                            $receipt=[regex]::Match($rows.Ack[0],$ackPattern,[Text.RegularExpressions.RegexOptions]::CultureInvariant)
                            if (!$receipt.Success) {continue}
                            $requestValue=$receipt.Groups['request'].Value; $frameValue=$receipt.Groups['frame'].Value
                            if (!(Positive-U64 $requestValue) -or !(Positive-U64 $frameValue)) {continue}
                            $next=Find-Button $doc 'lab-disconnect' $locale.Disconnect
                        }
                    }
                    if ($null -eq $next -or !$next.Current.IsEnabled -or $next.Current.ProcessId -ne $manager.Id) {continue}
                    $valid += [pscustomobject]@{Hwnd=$hwnd; Locale=$locale.Tag; Session=$sessionValue; Request=$requestValue; Frame=$frameValue; Button=$next; Doc=$doc}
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
function Wait-DiagnosticButton([string]$id,[string]$ru,[string]$en,[string]$statusRu='', [string]$statusEn='', [bool]$requireRows=$false) {
    $timer=[Diagnostics.Stopwatch]::StartNew()
    do {
        Assert-OwnProcess $manager $managerBinary
        Assert-OwnProcess $peer $peerBinary
        try {
            $view=Find-PhaseView 'ack' $initial.Hwnd $initial.Locale $connected.Session
            if ($null -ne $view) {
                $doc=$view.Doc
                $name=if($initial.Locale -eq 'ru'){$ru}else{$en}
                $wanted=if($initial.Locale -eq 'ru'){$statusRu}else{$statusEn}
                $control=Find-Button $doc $id $name
                if ($null -ne $control -and $control.Current.IsEnabled -and $control.Current.ProcessId -eq $manager.Id -and ([string]::IsNullOrEmpty($wanted) -or (Has-Name $doc 'advanced-status' $wanted))) {
                    if ($requireRows) {
                        $groups=@($doc.FindAll($desc,$group))
                        $summary=@($groups|Where-Object {$_.Current.AutomationId -ceq 'advanced-observation'})
                        $rows=@($groups|Where-Object {$_.Current.AutomationId -cmatch '^advanced-effect-G(?:0[1-9]|1[01])$'})
                        if($summary.Count -ne 1 -or $rows.Count -ne 11) {throw 'Expected one real advanced observation and eleven accessible effect groups.'}
                        $revisionText=if($initial.Locale -eq 'ru'){'Ревизия runtime: 1 · '}else{'Runtime revision: 1 · '}
                        if(!$summary[0].Current.Name.StartsWith($revisionText,[StringComparison]::Ordinal)){throw 'Diagnostic observation does not match acknowledged revision.'}
                        $ids=@($rows|ForEach-Object {$_.Current.AutomationId}|Sort-Object -Unique)
                        if($ids.Count -ne 11){throw 'Duplicate diagnostic effect groups.'}
                        $notApplied=if($initial.Locale -eq 'ru'){'Игровые эффекты применены: Нет'}else{'Game effects applied: No'}
                        foreach($effect in $rows){if(!$effect.Current.Name.EndsWith($notApplied,[StringComparison]::Ordinal)){throw 'Unexpected claimed game effect.'}}
                    }
                    return [pscustomobject]@{Button=$control;Hwnd=$view.Hwnd}
                }
            }
        } catch [Windows.Automation.ElementNotAvailableException] { $diag.Stale++ }
        Start-Sleep -Milliseconds 150
    } while ($timer.Elapsed.TotalSeconds -lt 30)
    Show-OwnedUiaFailure $manager $managerBinary.FullName $initial.Hwnd "advanced control=$id"
    throw "Required owned advanced diagnostic control unavailable: $id"
}
function Assert-ExactKeys($object,[string[]]$keys) {
    if($object -isnot [System.Collections.IDictionary] -or $object.Count -ne $keys.Count){throw 'Diagnostic JSON object is not the exact closed schema.'}
    foreach($key in $keys){if(@($object.Keys) -cnotcontains $key){throw 'Diagnostic JSON key set mismatch.'}}
}
function Assert-RedactedReport([string]$text) {
    if([string]::IsNullOrEmpty($text) -or [Text.Encoding]::UTF8.GetByteCount($text) -gt 262144){throw 'Missing/oversized diagnostic clipboard.'}
    if($text.Contains($connected.Session,[StringComparison]::Ordinal) -or $text.Contains(('{0}{1}{0}' -f [char]34,$acknowledged.Request),[StringComparison]::Ordinal) -or $text -cmatch '"(?:session_id|request_id|config|profile|path)"'){throw 'Private wire/config/path field in diagnostic export.'}
    $r=ConvertFrom-Json -InputObject $text -Depth 32 -AsHashtable
    Assert-ExactKeys $r @('schema_version','privacy','build','runtime','lab','game')
    Assert-ExactKeys $r.build @('status','reason')
    Assert-ExactKeys $r.runtime @('status','observation')
    Assert-ExactKeys $r.runtime.observation @('session_scope','runtime_revision','status_frame','metrics_frame','submitted_frames','cpu_submit','master_requested','effects')
    Assert-ExactKeys $r.runtime.observation.status_frame @('status','frame_id')
    Assert-ExactKeys $r.runtime.observation.metrics_frame @('status','frame_id')
    Assert-ExactKeys $r.runtime.observation.cpu_submit @('status','nanoseconds')
    Assert-ExactKeys $r.lab @('status','reason')
    Assert-ExactKeys $r.game @('status','reason','fps','effects_applied')

    if($r.schema_version -ne 1 -or $r.privacy -cne 'allowlist_no_unique_session_or_paths' -or
       $r.runtime.status -cne 'reported_owned_harness' -or $r.runtime.observation.runtime_revision -cne '1' -or
       $r.build.status -cne 'unavailable' -or $r.build.reason -cne 'not_provided' -or
       $r.lab.status -cne 'unavailable' -or $r.lab.reason -cne 'not_collected' -or $r.game.reason -cne 'owned_laboratory_only' -or $r.game.effects_applied -cne 'unavailable' -or $r.game.status -cne 'unavailable' -or $r.game.fps -cne 'unavailable'){throw 'Diagnostic provenance mismatch.'}
    $o=$r.runtime.observation
    if($o.session_scope -cne 'current_report_local_owned_session' -or $o.status_frame.status -cne 'observed' -or $o.metrics_frame.status -cne 'observed' -or
       !(Positive-U64 $o.submitted_frames) -or !(Positive-U64 $o.status_frame.frame_id) -or !(Positive-U64 $o.metrics_frame.frame_id) -or
       [UInt64]$o.status_frame.frame_id -gt [UInt64]$o.metrics_frame.frame_id -or
       [UInt64]$o.submitted_frames -gt [UInt64]$o.metrics_frame.frame_id -or
       $o.cpu_submit.status -cne 'reported' -or $o.cpu_submit.nanoseconds -cnotmatch '^(0|[1-9][0-9]{0,19})$'){
        throw 'Missing or incoherent actual owned submission observations.'
    }
    if($o.effects.Count -ne 11){throw 'Incomplete diagnostic effects.'}
    for($i=0;$i -lt 11;$i++){
        $e=$o.effects[$i]; $id='G{0:d2}' -f ($i+1)
        Assert-ExactKeys $e @('effect','requested','effective_intent','availability','applied')
        if($e.effect -cne $id -or $e.applied -ne $false -or $e.availability -cne 'unavailable' -or $e.effective_intent -ne ($e.requested -and $o.master_requested)){throw "Invalid effect row $id"}
    }
    return [pscustomobject]@{Bytes=[Text.Encoding]::UTF8.GetByteCount($text); Frames=$o.submitted_frames; Cpu=$o.cpu_submit.nanoseconds}
}
$clipboardOwned=$false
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
    # This fixture has no selected game/root receipt. Do not invent one;
    # only verify the unavailable native preview while connected/disconnected.
    Assert-SupportPreviewRefused $connected
    Invoke-Once $connected 'Reset G01'
    $acknowledged=Wait-Phase 'ack' 25 $initial.Hwnd $initial.Locale $connected.Session
    # Prove the privacy check is sensitive to the actual correlated ACK token,
    # even when placed under an otherwise unknown key rather than request_id.
    $leakRejected=$false
    try {
        $leak='{"witness":"'+$acknowledged.Request+'"}'
        [void](Assert-RedactedReport $leak)
    } catch {
        if($_.Exception.Message -cne 'Private wire/config/path field in diagnostic export.'){throw}
        $leakRejected=$true
    }
    if(!$leakRejected){throw 'Actual ACK token privacy witness failed.'}

    Invoke-Once (Wait-DiagnosticButton 'advanced-toggle' 'Расширенная диагностика' 'Advanced diagnostics') 'Open advanced diagnostics'
    Invoke-Once (Wait-DiagnosticButton 'advanced-read' 'Прочитать диагностический отчёт' 'Read diagnostic report') 'Read three diagnostic replies'
    $copy=Wait-DiagnosticButton 'advanced-copy' 'Копировать очищенный JSON' 'Copy redacted JSON' 'Отчёт собственного стенда готов.' 'Owned-lab report ready.' $true
    # Only the disposable hosted runner's clipboard, no user machine. A unique
    # sentinel prevents a preexisting valid clipboard value from satisfying this gate.
    $sentinel='gge-diagnostics-' + [guid]::NewGuid().ToString('N')
    Set-Clipboard -Value $sentinel
    $clipboardOwned=$true
    Invoke-Once $copy 'Copy redacted diagnostic report'
    $timer=[Diagnostics.Stopwatch]::StartNew()
    $report=$null
    do {
        $clip=Get-Clipboard -Raw
        if(![string]::IsNullOrEmpty($clip) -and $clip -cne $sentinel){$report=Assert-RedactedReport $clip;break}
        Start-Sleep -Milliseconds 100
    }while($timer.Elapsed.TotalSeconds -lt 10)
    if($null -eq $report){throw 'Explicit owned UIA copy did not publish diagnostic JSON.'}
    [void](Wait-DiagnosticButton 'advanced-copy' 'Копировать очищенный JSON' 'Copy redacted JSON' 'Запрошено копирование очищенного отчёта.' 'Redacted report copy requested.' $true)
    $acknowledged=Wait-Phase 'ack' 10 $initial.Hwnd $initial.Locale $connected.Session
    Invoke-Once $acknowledged 'Disconnect'
    $offline=Wait-Phase 'disconnected' 10 $initial.Hwnd $initial.Locale
    Assert-SupportPreviewRefused $offline
    $noReport=if($initial.Locale -eq 'ru'){'Нет свежего отчёта. Явно прочитайте стенд.'}else{'No current report. Explicitly read the lab.'}
    if(!(Has-Name $offline.Doc 'advanced-status' $noReport)){throw 'Disconnect failed to invalidate diagnostic report.'}
    $copyLabel=if($initial.Locale -eq 'ru'){'Копировать очищенный JSON'}else{'Copy redacted JSON'}
    $oldCopy=Find-Button $offline.Doc 'advanced-copy' $copyLabel
    if($null -eq $oldCopy -or $oldCopy.Current.IsEnabled){throw 'Disconnect left diagnostic export authority.'}
    if ((Get-FileHash -LiteralPath $managerBinary.FullName -Algorithm SHA256).Hash -cne $managerHash -or
        (Get-FileHash -LiteralPath $peerBinary.FullName -Algorithm SHA256).Hash -cne $peerHash) {throw 'Built executable changed during smoke.'}
    Write-Output "PASS owned native advanced diagnostics UIA: driver=warp scope=owned_harness locale=$($initial.Locale) revision=1 read=3 effects=11 applied=false export=clipboard redacted=true bytes=$($report.Bytes) submittedFrames=$($report.Frames) cpuSubmitNs=$($report.Cpu) disconnected=true savedFile=false (native no-clobber file fixture separate) managerSha256=$managerHash harnessSha256=$peerHash"
} catch {
    $smokeFailed=$true
    Show-GgeUiaStartupLog $startupLog
    throw
} finally {
    if($clipboardOwned){try {Set-Clipboard -Value ''} catch {Write-Warning 'Hosted clipboard cleanup refused; owned processes still cleaned.'}}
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
        Write-Warning "Owned diagnostics cleanup refused: $($_.Exception.GetType().FullName). Original proof failure retained."
    }
}
