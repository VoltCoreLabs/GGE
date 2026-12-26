# Strict same-window UI Automation proof for the actual native GPUI Manager.
# No game, local preset read/write, global input, browser, or WebView profile.
[CmdletBinding(DefaultParameterSetName='Run')]
param(
    [Parameter(Mandatory,ParameterSetName='Run')][string]$Exe,
    [Parameter(ParameterSetName='Run')][switch]$ExerciseLanguage,
    [Parameter(ParameterSetName='Run')][switch]$ExerciseConflicts,
    [Parameter(Mandatory,ParameterSetName='Test')][switch]$ObserverSelfTest
)
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
function Select-ReceiptRoot($sets,[string]$expectedVersion,[string]$offline) {
    for ($i=0;$i -lt $sets.Count;$i++){
        if($sets[$i].Known -ccontains $expectedVersion -and $sets[$i].Known -ccontains $offline){return $i}
    }
    return -1
}
if($ObserverSelfTest){
    $v='1.2.3';$offline='Движок не подключён'
    $split=@([pscustomobject]@{Known=@($v)},[pscustomobject]@{Known=@($offline)})
    if((Select-ReceiptRoot $split $v $offline) -ne -1){throw 'split roots must not satisfy the gate'}
    $good=@([pscustomobject]@{Known=@('unrelated')},[pscustomobject]@{Known=@($v,$offline)})
    if((Select-ReceiptRoot $good $v $offline) -ne 1){throw 'valid receipt in later owned root missed'}
    if((Select-ReceiptRoot $good '2.0.0' $offline) -ne -1){throw 'wrong version'}
    if((Select-ReceiptRoot $good $v 'Engine disconnected') -ne -1){throw 'unexpected initial locale'}
    Write-Output 'PASS observer only: split roots, later root, wrong version and locale. No native launch.'
    return
}
if($ExerciseConflicts -and (!$ExerciseLanguage -or !$IsWindows -or $env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted')){throw 'Conflict fixture requires hosted Windows and language exercise.'}
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
. (Join-Path $PSScriptRoot '../../../scripts/owned-native-uia.ps1')
$metadata=Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot '../Cargo.toml')
$match=[regex]::Match($metadata,'(?m)^version = "(?<v>[0-9]+\.[0-9]+\.[0-9]+)"$')
if(!$match.Success){throw 'Manager Cargo package version not found.'}
$version=$match.Groups['v'].Value
$binary=Get-Item -LiteralPath $Exe
if($binary.PSIsContainer -or $binary.Name -cne 'gge-manager.exe' -or $binary.Length -le 0 -or ($binary.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Expected ordinary Manager EXE.'}
$sha=(Get-FileHash -LiteralPath $binary.FullName -Algorithm SHA256).Hash
$pe=$binary.VersionInfo
if($pe.ProductName -cne 'GGE Manager' -or $pe.OriginalFilename -cne 'gge-manager.exe' -or $pe.FileVersion -cne "$version.0" -or $pe.ProductVersion -cne "$version.0"){throw 'Native PE version/product identity mismatch.'}
$desc=[Windows.Automation.TreeScope]::Descendants
function IdCondition([string]$id){return [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::AutomationIdProperty,$id)}
function NameCondition([string]$name){return [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::NameProperty,$name)}
function RoleCondition($role){return [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ControlTypeProperty,$role)}
function Find-Id($root,[string]$id,[string]$name='',$role=$null){
    $terms=@((IdCondition $id))
    if($name){$terms+=NameCondition $name}
    if($null -ne $role){$terms+=RoleCondition $role}
    $condition=$terms[0]
    if($terms.Count -gt 1){$condition=[Windows.Automation.AndCondition]::new([Windows.Automation.Condition[]]$terms)}
    $items=$root.FindAll($desc,$condition)
    if($items.Count -gt 1){throw "Ambiguous owned GPUI control: $id"}
    if($items.Count -eq 1){return $items[0]}
    return $null
}
$process=$null
$startupLog=$null
$smokeFailed=$false
$diag=@{MaxRoots=0;Polls=0;Stale=0}
function Assert-OwnProcess {
    Assert-GgeUiaProcess $process $binary.FullName
}
function Wait-Receipt([bool]$english,[int]$seconds,[long]$expectedHwnd=0){
    $timer=[Diagnostics.Stopwatch]::StartNew()
    $offline=if($english){'Engine disconnected'}else{'Движок не подключён'}
    $lab=if($english){'No lab connection.'}else{'Нет соединения со стендом.'}
    $local=if($english){'No local revision'}else{'Нет локальной версии'}
    $language=if($english){'Переключить на русский'}else{'Switch to English'}
    do{
        Assert-OwnProcess
        $roots=@(Get-OwnedUiaRoots $process $binary.FullName $expectedHwnd)
        $diag.Polls++;$diag.MaxRoots=[Math]::Max($diag.MaxRoots,$roots.Count)
        $valid=@()
        foreach($candidate in $roots){
            try{
                $hwnd=$candidate.Hwnd
                $doc=Find-OwnedDocument $candidate.Root 'manager-main'
                if($null -eq $doc){continue}
                if($null -eq (Find-Id $doc 'manager-version' $version) -or $null -eq (Find-Id $doc 'engine-status' $offline) -or $null -eq (Find-Id $doc 'lab-status' $lab) -or $null -eq (Find-Id $doc 'preset-status' $local)){continue}
                if($null -ne (Find-Id $doc 'lab-session') -or $null -ne (Find-Id $doc 'lab-ack')){continue}
                $install=Find-Id $doc 'game-install' '' ([Windows.Automation.ControlType]::Button)
                $toggle=Find-Id $doc 'language' $language ([Windows.Automation.ControlType]::Button)
                if($null -eq $install -or $install.Current.IsEnabled -or $null -eq $toggle -or !$toggle.Current.IsEnabled -or $toggle.Current.ProcessId -ne $process.Id){continue}
                $valid += [pscustomobject]@{Hwnd=$hwnd;Toggle=$toggle}
            }catch [Windows.Automation.ElementNotAvailableException]{$diag.Stale++}
        }
        if($valid.Count -gt 1){throw 'Ambiguous valid native Manager windows.'}
        if($valid.Count -eq 1){return $valid[0]}
        Start-Sleep -Milliseconds 150
    }while($timer.Elapsed.TotalSeconds -lt $seconds)
    Show-OwnedUiaFailure $process $binary.FullName $expectedHwnd "manager-main offline english=$english"
    throw "Native GPUI same-window receipt not established; polls=$($diag.Polls) maxOwnedRoots=$($diag.MaxRoots) stale=$($diag.Stale). No fallback."
}
# Hosted-only extension of this same no-peer receipt. The only folder opened
# is freshly created by this script; the marker names hold inert data, no EXEs.
$conflictFixture=$null
$fixtureHashes=@{}
function Conflict-Wait([scriptblock]$predicate,[string]$description){
    $clock=[Diagnostics.Stopwatch]::StartNew()
    do{
        Assert-OwnProcess
        try{$result=& $predicate;if($null -ne $result -and $result -ne $false){return $result}}catch [Windows.Automation.ElementNotAvailableException]{}
        Start-Sleep -Milliseconds 100
    }while($clock.Elapsed.TotalSeconds -lt 8)
    Show-OwnedUiaFailure $process $binary.FullName $initial.Hwnd 'game conflicts'
    throw "Exact hosted conflict receipt not observed: $description"
}
function Conflict-Document {
    $docs=@(foreach($window in (Get-OwnedUiaRoots $process $binary.FullName $initial.Hwnd)){
        $doc=Find-OwnedDocument $window.Root 'manager-main'
        if($null -ne $doc){$doc}
    })
    if($docs.Count -gt 1){throw 'Ambiguous owned Manager document.'}
    if($docs.Count -eq 1){return $docs[0]}
}
function Conflict-Invoke($item,[long]$hwnd){
    Assert-OwnProcess
    if(![GgeOwnedNativeWindows]::Owns([IntPtr]$hwnd,[uint32]$process.Id) -or ![GgeOwnedNativeWindows]::IsWindowVisible([IntPtr]$hwnd) -or $item.Current.ProcessId -ne $process.Id -or !$item.Current.IsEnabled -or $item.Current.ControlType -ne [Windows.Automation.ControlType]::Button){throw 'Conflict UI authority changed.'}
    $item.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
}
function Conflict-Button([string]$id,[string]$name){
    $item=Conflict-Wait { $doc=Conflict-Document;if($null -eq $doc){return};$b=Find-Id $doc $id $name ([Windows.Automation.ControlType]::Button);if($null -ne $b -and $b.Current.IsEnabled){return $b} } $id
    Conflict-Invoke $item $initial.Hwnd
}
function Conflict-Dialog([bool]$cancel){
    $dialog=Conflict-Wait {
        $matches=@(foreach($window in (Get-OwnedUiaRoots $process $binary.FullName)){
            if(![GgeOwnedConflictDialog]::IsDialog([IntPtr]$window.Hwnd,[IntPtr]$initial.Hwnd)){continue}
            $buttons=@($window.Root.FindAll($desc,(RoleCondition ([Windows.Automation.ControlType]::Button))) | Where-Object {$_.Current.Name -ceq $(if($cancel){'Cancel'}else{'Select GTA V folder'}) -and $_.Current.ProcessId -eq $process.Id})
            if($buttons.Count -gt 1){throw 'Ambiguous affirmative/cancel native dialog control.'}
            if($buttons.Count -ne 1){continue}
            $edit=@($window.Root.FindAll($desc,(RoleCondition ([Windows.Automation.ControlType]::Edit))) | Where-Object {$_.Current.Name -cin @('Folder:','Folder','File name:','File name') -and $_.Current.ProcessId -eq $process.Id})
            if($edit.Count -gt 1){throw 'Ambiguous native folder editor.'}
            if($cancel -or $edit.Count -eq 1){[pscustomobject]@{Hwnd=$window.Hwnd;Edit=$edit;Button=$buttons[0]}}
        })
        if($matches.Count -gt 1){throw 'Ambiguous owned folder dialog.'}
        if($matches.Count -eq 1){return $matches[0]}
    } 'native folder dialog'
    Assert-OwnProcess
    if(![GgeOwnedNativeWindows]::Owns([IntPtr]$initial.Hwnd,[uint32]$process.Id) -or ![GgeOwnedNativeWindows]::IsWindowVisible([IntPtr]$initial.Hwnd) -or ![GgeOwnedNativeWindows]::Owns([IntPtr]$dialog.Hwnd,[uint32]$process.Id) -or ![GgeOwnedNativeWindows]::IsWindowVisible([IntPtr]$dialog.Hwnd) -or ![GgeOwnedConflictDialog]::IsDialog([IntPtr]$dialog.Hwnd,[IntPtr]$initial.Hwnd)){throw 'Exact modal ownership changed.'}
    if(!$cancel){
        $edit=$dialog.Edit[0]
        if($edit.Current.ProcessId -ne $process.Id -or !$edit.Current.IsEnabled){throw 'Owned folder editor authority changed.'}
        $value=$edit.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern)
        if($value.Current.IsReadOnly){throw 'Native folder editor is read-only.'}
        $value.SetValue($conflictFixture.FullName)
        if($value.Current.Value -cne $conflictFixture.FullName){throw 'Exact owned fixture folder was not set.'}
    }
    if(![GgeOwnedNativeWindows]::Owns([IntPtr]$initial.Hwnd,[uint32]$process.Id) -or ![GgeOwnedNativeWindows]::IsWindowVisible([IntPtr]$initial.Hwnd) -or ![GgeOwnedConflictDialog]::IsDialog([IntPtr]$dialog.Hwnd,[IntPtr]$initial.Hwnd)){throw 'Exact modal parent changed before Invoke.'}
    Conflict-Invoke $dialog.Button $dialog.Hwnd
}
function Write-ConflictMarker([string]$name){
    $path=Join-Path $conflictFixture.FullName $name
    $file=[IO.File]::Open($path,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
    try{$bytes=[Text.Encoding]::ASCII.GetBytes('Hosted inert marker: '+$name);$file.Write($bytes,0,$bytes.Length);$file.Flush($true)}finally{$file.Dispose()}
    $fixtureHashes[$name]=(Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash
}
function Assert-ConflictReport([bool]$rechecked){
    [void](Conflict-Wait {
        $doc=Conflict-Document;if($null -eq $doc){return}
        $present=if($rechecked){2}else{1};$missing=11-$present
        $rows=@{
            'game-conflict-status'='Unknown: incomplete or ambiguous check, or gge ownership unproven. Installation unavailable.'
            'game-conflict-selected'=('Selected folder: '+$conflictFixture.FullName)
            'game-conflict-scope'='Selected root has not passed the complete Legacy-shape check.'
            'game-conflict-counts'="Observed: $present · Absent: $missing · Unknown: 0"
            'game-conflict-graphics-proxy'="Graphics proxy names (not mod identity) · Observed: $([int]$rechecked) · Absent: $(3-[int]$rechecked) · Unknown: 0"
            'game-conflict-reshade-hints'='ReShade-related names (hints) · Observed: 1 · Absent: 2 · Unknown: 0'
            'game-conflict-enb-hints'='ENB-related names (hints) · Observed: 0 · Absent: 3 · Unknown: 0'
            'game-conflict-other-loader-hints'='Other loader names (hints) · Observed: 0 · Absent: 2 · Unknown: 0'
            'game-conflict-namespace'='gge · Missing · Presence does not prove GGE ownership; nothing is removed.'
            'game-conflict-marker-ReShade.ini'='ReShade.ini · Present'
            'game-conflict-marker-dxgi.dll'=$(if($rechecked){'dxgi.dll · Present'}else{'dxgi.dll · Missing'})
        }
        foreach($name in @('d3d11.dll','d3d9.dll','dinput8.dll','ReShadePreset.ini','enblocal.ini','enbseries.ini','ScriptHookV.dll','reshade-shaders','enbseries')){$rows['game-conflict-marker-'+$name]="$name · Missing"}
        foreach($id in $rows.Keys){$item=Find-Id $doc $id $rows[$id];if($null -eq $item -or $item.Current.ProcessId -ne $process.Id){return}}
        $button=Find-Id $doc 'game-install' 'Install' ([Windows.Automation.ControlType]::Button)
        if($null -eq $button -or $button.Current.IsEnabled){return}
        return $true
    } 'complete grouped Unknown report')
}
function Exercise-ConflictFixture {
    Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class GgeOwnedConflictDialog {
    [DllImport("user32.dll", ExactSpelling=true)] static extern IntPtr GetWindow(IntPtr hwnd, uint command);
    [DllImport("user32.dll", CharSet=CharSet.Unicode, ExactSpelling=true)] static extern int GetClassNameW(IntPtr hwnd, StringBuilder name, int maximum);
    public static bool IsDialog(IntPtr dialog, IntPtr owner) {
        if(dialog == IntPtr.Zero || owner == IntPtr.Zero || dialog == owner || GetWindow(dialog, 4) != owner) return false;
        var name = new StringBuilder(32);
        return GetClassNameW(dialog, name, name.Capacity) == 6 && String.Equals(name.ToString(), "#32770", StringComparison.Ordinal);
    }
}
'@
    $target=Get-Item -LiteralPath (Join-Path $PSScriptRoot '../../../target')
    if(!$target.PSIsContainer -or ($target.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Expected ordinary hosted target root.'}
    $script:conflictFixture=New-Item -ItemType Directory -Path (Join-Path $target.FullName ('gge-conflict-ui-'+[Guid]::NewGuid().ToString('N')))
    Write-ConflictMarker 'ReShade.ini'
    Conflict-Button 'game-folder' 'Choose folder'
    Conflict-Dialog $false
    Conflict-Button 'game-candidate-0' $conflictFixture.FullName
    Assert-ConflictReport $false
    Write-ConflictMarker 'dxgi.dll'
    Conflict-Button 'game-conflicts-refresh' 'Recheck conflicts'
    Assert-ConflictReport $true # old exact Missing/one-present report cannot pass
    # Keep the second real chooser open while checking stale retirement. Even
    # cancellation may not restore the retired observation as current evidence.
    Conflict-Button 'game-folder' 'Choose folder'
    [void](Conflict-Wait {
        $doc=Conflict-Document;if($null -eq $doc){return}
        if($null -ne (Find-Id $doc 'game-conflict-status' 'Checking selected sources; prior report retired.') -and $null -eq (Find-Id $doc 'game-conflict-counts') -and $null -eq (Find-Id $doc 'game-conflict-marker-dxgi.dll')){return $true}
    } 'previous report retired during chooser')
    Conflict-Dialog $true
    [void](Conflict-Wait {
        $doc=Conflict-Document;if($null -eq $doc){return}
        $refresh=Find-Id $doc 'game-conflicts-refresh' 'Recheck conflicts' ([Windows.Automation.ControlType]::Button)
        if($null -ne $refresh -and $refresh.Current.IsEnabled -and $null -ne (Find-Id $doc 'game-conflict-status' 'Conflicts not checked. Select a game folder and candidate.') -and $null -eq (Find-Id $doc 'game-conflict-counts') -and $null -eq (Find-Id $doc 'game-conflict-marker-dxgi.dll')){return $true}
    } 'canceled chooser leaves report retired')
    Write-Output 'PASS actual native selected read-only conflict UIA: grouped Unknown, 11 fixed rows, changed Recheck and canceled chooser retirement.'
}
function Remove-ConflictFixture {
    if($null -eq $conflictFixture){return}
    $folder=Get-Item -LiteralPath $conflictFixture.FullName
    $parent=Get-Item -LiteralPath (Join-Path $PSScriptRoot '../../../target')
    if(!$parent.PSIsContainer -or ($parent.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0 -or $folder.FullName -cne $conflictFixture.FullName -or $folder.Parent.FullName -cne $parent.FullName -or !$folder.PSIsContainer -or ($folder.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Conflict fixture root changed; preserved.'}
    $files=@(Get-ChildItem -LiteralPath $folder.FullName -Force)
    if($files.Count -ne $fixtureHashes.Count){throw 'Conflict fixture inventory changed; preserved.'}
    foreach($file in $files){
        if($file.PSIsContainer -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0 -or $file.LinkType -or $fixtureHashes.Keys -cnotcontains $file.Name -or (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash -cne $fixtureHashes[$file.Name] -or @(Get-Item -LiteralPath $file.FullName -Stream * | Where-Object Stream -ne ':$DATA').Count -ne 0){throw 'Conflict fixture marker changed; preserved.'}
    }
    foreach($file in $files){Remove-Item -LiteralPath $file.FullName}
    Remove-Item -LiteralPath $folder.FullName # never recurse
}

try{
    $startupLog=New-GgeUiaStartupLog ([IO.Path]::GetTempPath())
    $process=Start-Process -FilePath $binary.FullName -PassThru -WindowStyle Normal -RedirectStandardError $startupLog.Stderr
    Assert-OwnProcess
    $initial=Wait-Receipt $false 35
    if($ExerciseLanguage){
        Assert-OwnProcess
        if(![GgeOwnedNativeWindows]::Owns([IntPtr]$initial.Hwnd,[uint32]$process.Id) -or ![GgeOwnedNativeWindows]::IsWindowVisible([IntPtr]$initial.Hwnd) -or $initial.Toggle.Current.ProcessId -ne $process.Id -or !$initial.Toggle.Current.IsEnabled){throw 'Owned language control authority changed.'}
        $initial.Toggle.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
        $english=Wait-Receipt $true 10 $initial.Hwnd
        if($ExerciseConflicts){
            Exercise-ConflictFixture
            $english=Wait-Receipt $true 10 $initial.Hwnd
        }
        Assert-OwnProcess
        if(![GgeOwnedNativeWindows]::Owns([IntPtr]$english.Hwnd,[uint32]$process.Id) -or ![GgeOwnedNativeWindows]::IsWindowVisible([IntPtr]$english.Hwnd) -or $english.Toggle.Current.ProcessId -ne $process.Id -or !$english.Toggle.Current.IsEnabled){throw 'Owned language control authority changed.'}
        $english.Toggle.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
        [void](Wait-Receipt $false 10 $initial.Hwnd)
        Write-Output 'PASS actual native GPUI language Invoke RU→EN→RU, same window and disconnected receipt.'
    }
    if((Get-FileHash -LiteralPath $binary.FullName -Algorithm SHA256).Hash -cne $sha){throw 'Manager EXE changed during smoke.'}
    Write-Output "PASS native GPUI Manager launch; exact version=$version; disconnected=true gameInstallDisabled=true localPresetInvokes=0 polls=$($diag.Polls) maxOwnedRoots=$($diag.MaxRoots) sha256=$sha"
}catch{
    $smokeFailed=$true
    Show-GgeUiaStartupLog $startupLog
    throw
}finally{
    try{
        Stop-GgeUiaProcess $process $binary.FullName
        Remove-GgeUiaStartupLog $startupLog
        if(!$smokeFailed){Remove-ConflictFixture}
    }catch{
        if(!$smokeFailed){throw}
        Write-Warning "Owned Manager cleanup refused: $($_.Exception.GetType().FullName). Original proof failure retained."
    }
}
