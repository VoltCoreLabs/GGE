# Explicit hosted Windows native UIA witness; no global input or game/runtime
# connection. One actual standalone WARP recorder, same owned Manager and its
# actual native file dialogs only. Mandatory on the future importer candidate.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$ManagerExe,[Parameter(Mandatory)][string]$RecorderExe)
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
if(!$IsWindows -or $env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted'){throw 'Hosted Windows lab import fixture only.'}
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
. (Join-Path $PSScriptRoot '../../../scripts/owned-native-uia.ps1')
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class GgeOwnedLabDialog {
    [DllImport("user32.dll", ExactSpelling=true)] static extern IntPtr GetWindow(IntPtr hwnd, uint command);
    [DllImport("user32.dll", CharSet=CharSet.Unicode, ExactSpelling=true)] static extern int GetClassNameW(IntPtr hwnd, StringBuilder name, int maximum);
    public static bool IsOwnedFileDialog(IntPtr dialog, IntPtr owner) {
        if(dialog == IntPtr.Zero || owner == IntPtr.Zero || dialog == owner || GetWindow(dialog, 4) != owner) return false; // GW_OWNER
        var name = new StringBuilder(32);
        return GetClassNameW(dialog, name, name.Capacity) == 6 && String.Equals(name.ToString(), "#32770", StringComparison.Ordinal);
    }
}
'@
$root=(Get-Item -LiteralPath (Join-Path $PSScriptRoot '../../..')).FullName
$release=(Get-Item -LiteralPath (Join-Path (Join-Path (Join-Path $root 'target') 'x86_64-pc-windows-msvc') 'release')).FullName
function ExactArtifact([string]$path,[string]$expected){
    $i=Get-Item -LiteralPath $path
    if($i.FullName -ine $expected -or $i.PSIsContainer -or $i.Length -le 0 -or ($i.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Expected exact built release fixture artifact.'}
    return $i
}
$manager=ExactArtifact $ManagerExe (Join-Path $release 'gge-manager.exe')
$recorder=ExactArtifact $RecorderExe (Join-Path (Join-Path $release 'examples') 'owned_diagnostics.exe')
$managerHash=(Get-FileHash -LiteralPath $manager.FullName -Algorithm SHA256).Hash
$recorderHash=(Get-FileHash -LiteralPath $recorder.FullName -Algorithm SHA256).Hash
$local=[Environment]::GetFolderPath('LocalApplicationData')
$profile=Join-Path $local 'io.voltcorelabs.gge.manager'
if(Test-Path -LiteralPath $profile){throw 'Offline witness requires absent fixed profile root; no existing store adopted.'}
$work=Join-Path (Join-Path $root 'target') ('gge-lab-import-'+[Guid]::NewGuid().ToString('N'))
if(Test-Path -LiteralPath $work){throw 'Fixture collision.'}
[IO.Directory]::CreateDirectory($work)|Out-Null
$fixture=Get-Item -LiteralPath $work
if(!$fixture.PSIsContainer -or ($fixture.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Expected ordinary private fixture directory.'}
$work=$fixture.FullName
$source=Join-Path $work 'standalone.json';$bad=Join-Path $work 'malformed.json';$saved=Join-Path $work 'export.json'
$lines=@(& $recorder.FullName --warp)
if($LASTEXITCODE -ne 0 -or $lines.Count -ne 1 -or [Text.Encoding]::UTF8.GetByteCount([string]$lines[0]) -gt 262144){throw 'Expected one bounded actual WARP diagnostic JSON line.'}
$text=[string]$lines[0]
$observation=ConvertFrom-Json -InputObject $text -Depth 32 -AsHashtable
if($observation.schema_version -ne 1 -or $observation.runtime.status -cne 'unavailable' -or $observation.runtime.reason -cne 'not_read' -or
   $observation.lab.status -cne 'reported_owned_lab' -or $observation.lab.observation.adapter.backend -cne 'warp' -or
   $observation.lab.observation.adapter.software_adapter -ne $true -or $observation.lab.observation.linked_to_runtime_session -ne $false -or
   $observation.lab.observation.is_performance_benchmark -ne $false -or $observation.game.fps -cne 'unavailable' -or
   $observation.lab.observation.raw_samples.Count -ne 4 -or $observation.lab.observation.summary.Count -ne 11){throw 'Expected actual standalone default WARP source; no runtime/game substitution.'}
$rows=$observation.lab.observation.raw_samples
$summary=$observation.lab.observation.summary
if($summary[0].counts.valid -lt 1 -or $summary[0].counts.skipped -ne 2){throw 'Missing actual calibrated and explicitly missing native receipts.'}
for($i=0;$i -lt 4;$i++){
    if($rows[$i].effect -cne 'G01' -or $rows[$i].frame_index -cne [string]$i -or $rows[$i].pass_index -ne 0){throw 'Actual source sample identity mismatch.'}
    $o=$rows[$i].outcome
    if($o.status -ceq 'interval'){
        $elapsed=([Numerics.BigInteger]::Parse($o.end_tick)-[Numerics.BigInteger]::Parse($o.start_tick))*[Numerics.BigInteger]1000000000
        if([Numerics.BigInteger]::Parse($o.frequency_hz) -le 0 -or $elapsed -lt 0 -or [Numerics.BigInteger]::Divide($elapsed,[Numerics.BigInteger]::Parse($o.frequency_hz)).ToString() -cne $o.elapsed_ns){throw 'Actual source interval arithmetic mismatch.'}
    }elseif($o.Contains('elapsed_ns')){throw 'Missing sample must not supply timing.'}
}
function Write-NewFixture([string]$path,[string]$value){
    $data=[Text.Encoding]::UTF8.GetBytes($value)
    $stream=[IO.File]::Open($path,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
    try{$stream.Write($data,0,$data.Length);$stream.Flush($true)}finally{$stream.Dispose()}
}
Write-NewFixture $source ($text+"`n")
$invalid=$text.Replace('"schema_version":1','"schema_version":1,"schema_version":1,"private_path":"fixture-secret"')
if($invalid -ceq $text){throw 'Nonvacuous malformed fixture required.'}
Write-NewFixture $bad $invalid
$sourceHash=(Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash
$badHash=(Get-FileHash -LiteralPath $bad -Algorithm SHA256).Hash
$script:process=$null;$script:hwnd=0L;$script:english=$false;$startupLog=$null;$ok=$false
$clipBefore=Get-Clipboard -Raw
$desc=[Windows.Automation.TreeScope]::Descendants
function Find-Id($doc,[string]$id){
    $condition=[Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::AutomationIdProperty,$id)
    $all=$doc.FindAll($desc,$condition)
    if($all.Count -gt 1){throw "Ambiguous exact owned UIA control: $id"}
    if($all.Count -eq 1){return $all[0]}
    return $null
}
function Read-Document {
    $docs=@(foreach($window in (Get-OwnedUiaRoots $script:process $manager.FullName $script:hwnd)){
        $doc=Find-OwnedDocument $window.Root 'manager-main'
        if($null -ne $doc){[pscustomobject]@{Doc=$doc;Hwnd=$window.Hwnd}}
    })
    if($docs.Count -gt 1){throw 'Ambiguous owned Manager workspace.'}
    if($docs.Count -ne 1){return $null}
    $doc=$docs[0].Doc
    $off=Find-Id $doc 'engine-status';$lab=Find-Id $doc 'lab-status';$install=Find-Id $doc 'game-install'
    $engine=if($script:english){'Engine disconnected'}else{'Движок не подключён'}
    $peer=if($script:english){'No lab connection.'}else{'Нет соединения со стендом.'}
    if($null -eq $off -or $null -eq $lab -or $null -eq $install -or $off.Current.Name -cne $engine -or $lab.Current.Name -cne $peer){return $null}
    if($install.Current.IsEnabled -or $null -ne (Find-Id $doc 'lab-session') -or $null -ne (Find-Id $doc 'lab-ack')){throw 'Imported file must never acquire live/game authority.'}
    if($script:hwnd -eq 0){$script:hwnd=$docs[0].Hwnd}
    return $doc
}
function Wait-Receipt([scriptblock]$predicate,[string]$description,[int]$seconds=30){
    $timer=[Diagnostics.Stopwatch]::StartNew()
    do{
        try{$value=& $predicate;if($null -ne $value -and $value -ne $false){return $value}}catch [Windows.Automation.ElementNotAvailableException]{}
        Start-Sleep -Milliseconds 100
    }while($timer.Elapsed.TotalSeconds -lt $seconds)
    Show-OwnedUiaFailure $script:process $manager.FullName $script:hwnd 'imported lab'
    throw "Exact owned UIA receipt unavailable: $description"
}
function Control([string]$id,[string]$name=''){
    Wait-Receipt {
        $doc=Read-Document;if($null -eq $doc){return}
        $item=Find-Id $doc $id
        if($null -ne $item -and $item.Current.ProcessId -eq $script:process.Id -and (!$name -or $item.Current.Name -ceq $name)){return $item}
    } $id
}
function Assert-Current($item,[long]$hwnd){
    Assert-GgeUiaProcess $script:process $manager.FullName
    if(![GgeOwnedNativeWindows]::Owns([IntPtr]$hwnd,[uint32]$script:process.Id) -or ![GgeOwnedNativeWindows]::IsWindowVisible([IntPtr]$hwnd) -or
       $item.Current.ProcessId -ne $script:process.Id -or !$item.Current.IsEnabled){throw 'Owned UIA control authority changed.'}
}
function Invoke-Button([string]$id,[string]$name){
    $item=Control $id $name
    if($item.Current.ControlType -ne [Windows.Automation.ControlType]::Button){throw 'Expected exact native Manager button.'}
    Assert-Current $item $script:hwnd
    $item.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
}
function Assert-CurrentDialog($item,[long]$hwnd){
    Assert-Current $item $hwnd
    if(![GgeOwnedNativeWindows]::Owns([IntPtr]$script:hwnd,[uint32]$script:process.Id) -or
       ![GgeOwnedNativeWindows]::IsWindowVisible([IntPtr]$script:hwnd) -or
       ![GgeOwnedLabDialog]::IsOwnedFileDialog([IntPtr]$hwnd,[IntPtr]$script:hwnd)){throw 'Exact modal owner or dialog class changed.'}
}
function Dialog-Path([string]$okName,[string]$path){
    # Pinned GPUI 0.3.0 uses IFileOpenDialog and sets our unique OK label;
    # Save uses IFileSaveDialog. Find the specific visible owned modal, never
    # desktop-global input/search; exact standard labeled File name Edit.
    $dialog=Wait-Receipt {
        $matches=@(foreach($window in (Get-OwnedUiaRoots $script:process $manager.FullName)){
            if(![GgeOwnedLabDialog]::IsOwnedFileDialog([IntPtr]$window.Hwnd,[IntPtr]$script:hwnd)){continue}
            $buttons=@($window.Root.FindAll($desc,[Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ControlTypeProperty,[Windows.Automation.ControlType]::Button)) | Where-Object {$_.Current.Name -ceq $okName -and $_.Current.ProcessId -eq $script:process.Id})
            if($buttons.Count -gt 1){throw 'Ambiguous owned modal affirmative control.'}
            if($buttons.Count -ne 1){continue}
            $edit=@($window.Root.FindAll($desc,[Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ControlTypeProperty,[Windows.Automation.ControlType]::Edit)) | Where-Object {$_.Current.Name -cin @('File name:','File name') -and $_.Current.ProcessId -eq $script:process.Id})
            if($edit.Count -gt 1){throw 'Ambiguous owned modal file-name editor.'}
            if($edit.Count -eq 1){[pscustomobject]@{Hwnd=$window.Hwnd;Edit=$edit[0];Button=$buttons[0]}}
        })
        if($matches.Count -gt 1){throw 'Ambiguous owned file modal.'}
        if($matches.Count -eq 1){return $matches[0]}
    } 'native file dialog'
    Assert-CurrentDialog $dialog.Edit $dialog.Hwnd
    $value=$dialog.Edit.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern)
    if($value.Current.IsReadOnly){throw 'Native owned file-name field is read-only.'}
    $value.SetValue($path)
    if($value.Current.Value -cne $path){throw 'Exact explicit dialog path was not set.'}
    Assert-CurrentDialog $dialog.Button $dialog.Hwnd
    $dialog.Button.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
}
try{
    $startupLog=New-GgeUiaStartupLog $work
    $script:process=Start-Process -FilePath $manager.FullName -PassThru -WindowStyle Normal -RedirectStandardError $startupLog.Stderr
    Assert-GgeUiaProcess $script:process $manager.FullName
    [void](Control 'engine-status' 'Движок не подключён')
    Invoke-Button 'language' 'Switch to English';$script:english=$true
    [void](Control 'engine-status' 'Engine disconnected')
    Invoke-Button 'advanced-toggle' 'Advanced diagnostics'
    if((Control 'imported-lab-copy').Current.IsEnabled -or (Control 'imported-lab-save').Current.IsEnabled){throw 'No export before explicit import.'}
    Invoke-Button 'imported-lab-open' 'Open standalone lab report'
    Dialog-Path 'Select standalone lab JSON' $source
    [void](Control 'imported-lab-status' 'Imported report structure checked. Source unauthenticated.')
    [void](Control 'imported-lab-source' 'Unauthenticated source: WARP (software adapter) · D3D11 FL 11_0')
    for($i=0;$i -lt 11;$i++){
        $id='G{0:d2}' -f ($i+1);$c=$summary[$i].counts
        if($summary[$i].effect -cne $id){throw 'Source effect order mismatch.'}
        $state=switch -CaseSensitive ($summary[$i].state){'raw_intervals_available'{'Reported valid intervals'} 'not_measured'{'Not measured'} 'no_valid_interval'{'No valid intervals'} default{throw 'Unexpected summary state.'}}
        [void](Control "imported-lab-effect-$id" "$id · $state · Valid: $($c.valid) · Discarded: $($c.discarded) · Skipped: $($c.skipped) · Unavailable: $($c.unavailable) · Pending: $($c.pending)")
    }
    foreach($r in $rows){
        $o=$r.outcome
        $detail=switch -CaseSensitive ($o.status){
            'interval'{"$($o.elapsed_ns) ns · ticks $($o.start_tick)..$($o.end_tick) · $($o.frequency_hz) Hz"}
            'discarded'{if($o.reason -cne 'clock_disjoint'){throw 'Unexpected native discard.'};'Discarded, timing unavailable: ClockDisjoint'}
            'skipped'{switch -CaseSensitive ($o.reason){'ring_full'{'Skipped, timing unavailable: RingFull'} 'effect_disabled'{'Skipped, timing unavailable: EffectDisabled'} default{throw 'Unexpected native skip.'}}}
            default{throw 'Unexpected actual recorder row.'}
        }
        [void](Control "imported-lab-sample-$($r.effect)-$($r.frame_index)-$($r.pass_index)" "Lab frame $($r.frame_index) · Pass $($r.pass_index) · $detail")
    }
    Set-Clipboard -Value 'GGE_OWNED_IMPORT_CLIPBOARD_SENTINEL'
    Invoke-Button 'imported-lab-copy' 'Copy imported JSON'
    [void](Wait-Receipt {if((Get-Clipboard -Raw) -ceq $text){return $true}} 'exact regenerated clipboard bytes')
    Invoke-Button 'imported-lab-save' 'Save new imported JSON'
    Dialog-Path 'Save' $saved
    [void](Control 'imported-lab-status' 'New file saved and verified.')
    if([IO.File]::ReadAllText($saved) -cne $text){throw 'Explicit new JSON differs from exact checked canonical source.'}
    $savedHash=(Get-FileHash -LiteralPath $saved -Algorithm SHA256).Hash
    $canonicalHash=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($text)))
    if($savedHash -cne $canonicalHash){throw 'Explicit saved bytes are not exact canonical UTF-8.'}
    Invoke-Button 'imported-lab-open' 'Open standalone lab report'
    Dialog-Path 'Select standalone lab JSON' $bad
    [void](Control 'imported-lab-status' 'Operation refused; source and existing files unchanged.')
    if((Control 'imported-lab-copy').Current.IsEnabled -or (Control 'imported-lab-save').Current.IsEnabled -or $null -ne (Find-Id (Read-Document) 'imported-lab-source')){throw 'Rejected replacement retained an actionable prior report.'}
    if((Get-Clipboard -Raw) -cne $text){throw 'Invalid import wrote clipboard.'}
    if(Test-Path -LiteralPath $profile){throw 'Read-only lab fixture created a profile store.'}
    if((Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash -cne $sourceHash -or (Get-FileHash -LiteralPath $bad -Algorithm SHA256).Hash -cne $badHash -or
       (Get-FileHash -LiteralPath $saved -Algorithm SHA256).Hash -cne $savedHash -or (Get-FileHash -LiteralPath $manager.FullName -Algorithm SHA256).Hash -cne $managerHash -or
       (Get-FileHash -LiteralPath $recorder.FullName -Algorithm SHA256).Hash -cne $recorderHash){throw 'Fixture inputs/export or actual build artifacts changed.'}
    $ok=$true
    Write-Output 'PASS actual standalone WARP source, exact owned Manager modal import, all 11 summary+4 raw row controls, explicit copy/new JSON, malformed refusal, no runtime/game authority.'
} finally {
    try{if($null -ne $script:process){Stop-GgeUiaProcess $script:process $manager.FullName -Graceful}}catch{if($ok){throw};Write-Warning 'Owned process cleanup failed; fixture preserved.'}
    try{Set-Clipboard -Value $(if($null -eq $clipBefore){''}else{$clipBefore})}catch{if($ok){throw};Write-Warning 'Clipboard restoration failed.'}
    if($null -ne $startupLog){if(!$ok){Show-GgeUiaStartupLog $startupLog}else{Remove-GgeUiaStartupLog $startupLog}}
    if($ok){
        # The hosted runner is disposable. Keep the three exact evidence files
        # in the unique fixture directory instead of granting a path-based
        # delete authority after the native handles have been released.
        $expected=@{'standalone.json'=$sourceHash;'malformed.json'=$badHash;'export.json'=$savedHash}
        $items=@(Get-ChildItem -LiteralPath $work -Force)
        if($items.Count -ne 3){throw 'Unexpected import fixture residue; preserve.'}
        foreach($item in $items){
            if(!$expected.ContainsKey($item.Name) -or $item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0 -or
               (Get-FileHash -LiteralPath $item.FullName -Algorithm SHA256).Hash -cne $expected[$item.Name]){throw 'Unexpected import fixture evidence; preserve.'}
            if(@(Get-Item -LiteralPath $item.FullName -Stream * | Where-Object Stream -CNE ':$DATA').Count -ne 0){throw 'Unexpected import fixture stream; preserve.'}
        }
    }
}
