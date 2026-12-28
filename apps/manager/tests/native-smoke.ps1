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
        # Only the hosted conflict exercise can leave native shell helper
        # HWNDs after a folder modal. A known retained main HWND does not
        # require all-PID enumeration; initial/nonconflict discovery is unchanged.
        $roots=@(if($ExerciseConflicts -and $expectedHwnd -ne 0){
            $retained=Read-ConflictRoot $expectedHwnd
            if($null -ne $retained){[pscustomobject]@{Hwnd=$expectedHwnd;Root=$retained}}
        }else{Get-OwnedUiaRoots $process $binary.FullName $expectedHwnd})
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
    # Failure while a folder modal is present must not walk its provider
    # or hit the old all-PID HWND cap. Only closed owned modal counts.
    try{
        $modalDiag=[GgeOwnedConflictDialog]::Observe([uint32]$process.Id,[IntPtr]$initial.Hwnd)
        if($modalDiag.Complete -and $modalDiag.Dialogs.Count -eq 0){Show-OwnedUiaFailure $process $binary.FullName $initial.Hwnd 'game conflicts'}
        else{Write-Host "NATIVE_CONFLICT_DIAG complete=$($modalDiag.Complete) samePid=$($modalDiag.SamePid) visible=$($modalDiag.Visible) direct=$($modalDiag.Direct)"}
    }catch{Write-Host 'NATIVE_CONFLICT_DIAG observation=unavailable'}
    throw "Exact hosted conflict receipt not observed: $description"
}
function Read-ConflictRoot([long]$nativeHwnd){
    Assert-OwnProcess
    $native=[IntPtr]$nativeHwnd
    if(![GgeOwnedNativeWindows]::Owns($native,[uint32]$process.Id) -or ![GgeOwnedNativeWindows]::IsWindowVisible($native)){return $null}
    try{
        $element=[Windows.Automation.AutomationElement]::FromHandle($native)
        if($null -eq $element -or $element.Current.ProcessId -ne $process.Id -or [long]$element.Current.NativeWindowHandle -ne $nativeHwnd -or
           ![GgeOwnedNativeWindows]::Owns($native,[uint32]$process.Id) -or ![GgeOwnedNativeWindows]::IsWindowVisible($native)){return $null}
        Assert-OwnProcess
        return $element
    }catch [Windows.Automation.ElementNotAvailableException]{return $null}
}
# A view-only jump must move the genuine viewport and keyboard focus.
# Use the same retained exact HWND reader as the native folder witness.
function Navigation-Visible($doc,$control){
    $view=$doc.Current.BoundingRectangle
    $rect=$control.Current.BoundingRectangle
    return (!$view.IsEmpty -and !$rect.IsEmpty -and $rect.Width -gt 0 -and $rect.Height -gt 0 -and
        $rect.Top -ge $view.Top -and $rect.Bottom -le $view.Bottom -and $rect.Right -gt $view.Left -and $rect.Left -lt $view.Right)
}
function Navigation-View([long]$hwnd,[bool]$atHome,[bool]$requireFocus){
    $root=Read-ConflictRoot $hwnd
    if($null -eq $root){return $null}
    $doc=Find-OwnedDocument $root 'manager-main'
    if($null -eq $doc -or $doc.Current.ProcessId -ne $process.Id){return $null}
    $homeHeading=Find-Id $doc 'home-heading' 'Local game installation'
    $diagnostics=Find-Id $doc 'advanced-toggle' 'Advanced diagnostics' ([Windows.Automation.ControlType]::Button)
    $targetId=if($atHome){'workspace-home'}else{'workspace-diagnostics'}
    $section=Find-Id $doc $targetId
    if($null -eq $homeHeading -or $null -eq $diagnostics -or $null -eq $section -or
       $homeHeading.Current.ProcessId -ne $process.Id -or $diagnostics.Current.ProcessId -ne $process.Id -or $section.Current.ProcessId -ne $process.Id){return $null}
    if((Navigation-Visible $doc $homeHeading) -ne $atHome -or (Navigation-Visible $doc $diagnostics) -eq $atHome -or
       ($requireFocus -and !$section.Current.HasKeyboardFocus)){return $null}
    return $root
}
function Wait-Navigation([long]$hwnd,[bool]$atHome,[bool]$requireFocus){
    $clock=[Diagnostics.Stopwatch]::StartNew()
    do{
        Assert-OwnProcess
        try{
            $root=Navigation-View $hwnd $atHome $requireFocus
            if($null -ne $root){return $root}
        }catch [Windows.Automation.ElementNotAvailableException]{}
        Start-Sleep -Milliseconds 100
    }while($clock.Elapsed.TotalSeconds -lt 8)
    throw "Native navigation viewport/focus not established; home=$atHome focusRequired=$requireFocus. No repeated Invoke."
}
function Exercise-Navigation([long]$hwnd){
    $root=Wait-Navigation $hwnd $true $false
    $button=Find-Id $root 'nav-diagnostics' 'Diagnostics' ([Windows.Automation.ControlType]::Button)
    if($null -eq $button){throw 'Missing native Diagnostics jump.'}
    Conflict-Invoke $button $hwnd
    $root=Wait-Navigation $hwnd $false $true
    $button=Find-Id $root 'nav-home' 'Home / game' ([Windows.Automation.ControlType]::Button)
    if($null -eq $button){throw 'Missing native Home jump.'}
    Conflict-Invoke $button $hwnd
    [void](Wait-Navigation $hwnd $true $true)
    [void](Wait-Receipt $true 10 $hwnd)
    Write-Output 'PASS actual native GPUI section navigation Home→Diagnostics→Home; viewport/focus changed, same window and disconnected receipt.'
}
function Conflict-Document {
    # During the actual folder modal the process owns >16 top-level HWNDs.
    # Read the exact previously retained main HWND/provider directly, as the
    # actual folder witness proved, never enumerate all same-PID helpers.
    $root=Read-ConflictRoot $initial.Hwnd
    if($null -eq $root){return $null}
    $doc=Find-OwnedDocument $root 'manager-main'
    if($null -ne $doc -and $doc.Current.ProcessId -eq $process.Id){return $doc}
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
function Assert-ExactConflictFolder([string]$candidatePath){
    if($script:conflictDialogStage -cne 'select' -or $null -eq $conflictFixture -or
       $candidatePath -cne $conflictFixture.FullName -or [IO.Path]::GetFullPath($candidatePath) -cne $candidatePath -or
       $candidatePath.Length -gt 2048){throw 'Expected exact private fixture folder in explicit selection stage.'}
    $folder=Get-Item -LiteralPath $candidatePath
    $targetRoot=Get-Item -LiteralPath (Join-Path $PSScriptRoot '../../../target')
    if(!$targetRoot.PSIsContainer -or ($targetRoot.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0 -or
       !$folder.PSIsContainer -or $folder.FullName -cne $conflictFixture.FullName -or $folder.Parent.FullName -cne $targetRoot.FullName -or
       ($folder.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Exact private folder fixture changed.'}
    $items=@(Get-ChildItem -LiteralPath $folder.FullName -Force)
    if($fixtureHashes.Count -ne 1 -or $items.Count -ne 1 -or $items[0].Name -cne 'ReShade.ini' -or
       !$fixtureHashes.ContainsKey('ReShade.ini') -or $items[0].PSIsContainer -or $items[0].LinkType -or
       ($items[0].Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0 -or
       (Get-FileHash -LiteralPath $items[0].FullName -Algorithm SHA256).Hash -cne $fixtureHashes['ReShade.ini'] -or
       @(Get-Item -LiteralPath $items[0].FullName -Stream * | Where-Object Stream -ne ':$DATA').Count -ne 0){throw 'Exact private inert marker changed.'}
}
function Observe-ConflictModal {
    Assert-OwnProcess
    $observation=[GgeOwnedConflictDialog]::Observe([uint32]$process.Id,[IntPtr]$initial.Hwnd)
    if(!$observation.Complete -or $observation.Dialogs.Count -gt 1){throw 'Bounded owned folder modal observation incomplete or ambiguous.'}
    return $observation
}
function Assert-CurrentConflictModal([long]$nativeHwnd){
    $observation=Observe-ConflictModal
    if($observation.Dialogs.Count -ne 1 -or $observation.Dialogs[0].ToInt64() -ne $nativeHwnd -or
       ![GgeOwnedConflictDialog]::Foreground([IntPtr]$nativeHwnd,[IntPtr]$initial.Hwnd,[uint32]$process.Id) -or
       $null -eq (Read-ConflictRoot $nativeHwnd) -or
       ![GgeOwnedConflictDialog]::Foreground([IntPtr]$nativeHwnd,[IntPtr]$initial.Hwnd,[uint32]$process.Id)){throw 'Exact current foreground folder modal/root changed.'}
    Assert-OwnProcess
}
function Conflict-Dialog([bool]$cancel){
    if(($cancel -and $script:conflictDialogStage -cne 'cancel') -or (!$cancel -and $script:conflictDialogStage -cne 'select')){throw 'Unexpected folder dialog stage.'}
    if(!$cancel){Assert-ExactConflictFolder $conflictFixture.FullName}
    $script:retainedConflictModal=0L
    $script:folderNativeProbe=$null
    try{
        $dialog=Conflict-Wait {
            $observation=Observe-ConflictModal
            if($observation.Dialogs.Count -ne 1){return}
            $modalHwnd=$observation.Dialogs[0].ToInt64()
            if($script:retainedConflictModal -ne 0 -and $script:retainedConflictModal -ne $modalHwnd){throw 'Exact retained folder modal replaced.'}
            $script:retainedConflictModal=$modalHwnd
            if(![GgeOwnedConflictDialog]::Foreground([IntPtr]$modalHwnd,[IntPtr]$initial.Hwnd,[uint32]$process.Id) -or
               $null -eq (Read-ConflictRoot $modalHwnd)){return}
            Assert-OwnProcess
            $native=[GgeOwnedConflictDialog]::Qualify([IntPtr]$modalHwnd,[IntPtr]$initial.Hwnd,[uint32]$process.Id)
            Assert-OwnProcess
            $script:folderNativeProbe=$native
            if($native.FirstPositive -gt 1 -or $native.SecondPositive -gt 1){throw 'Ambiguous positively labelled direct native folder fields.'}
            if($null -ne $native.Bound){Assert-CurrentConflictModal $modalHwnd;return [pscustomobject]@{Hwnd=$modalHwnd;Bound=$native.Bound}}
        } 'native folder dialog exact positive direct controls'
        Assert-CurrentConflictModal $dialog.Hwnd
        Write-Host "NATIVE_CONFLICT_DIALOG stage=$script:conflictDialogStage retainedForegroundRoot=True directFieldPositiveTwice=True affirmativePositiveTwice=True cancelPositiveTwice=True"
        if($cancel){
            # No folder value is read or set on the explicit Cancel path.
            if(![GgeOwnedConflictDialog]::CancelExactFolder($dialog.Bound)){throw 'Exact native Cancel action refused or uncertain; no retry.'}
        }else{
            Assert-ExactConflictFolder $conflictFixture.FullName
            Assert-CurrentConflictModal $dialog.Hwnd
            if(![GgeOwnedConflictDialog]::SetExactFolder($dialog.Bound,$conflictFixture.FullName)){throw 'Exact native folder entry/readback refused; no retry.'}
            Assert-CurrentConflictModal $dialog.Hwnd
            Write-Host 'NATIVE_CONFLICT_DIALOG exactPrivateFolderReadback=True'
            Assert-ExactConflictFolder $conflictFixture.FullName
            Assert-CurrentConflictModal $dialog.Hwnd
            if(![GgeOwnedConflictDialog]::SelectExactFolder($dialog.Bound,$conflictFixture.FullName)){throw 'Exact native folder affirmative refused or uncertain; no retry.'}
        }
        Assert-OwnProcess
        $after=Observe-ConflictModal
        if($after.Dialogs.Count -eq 1 -and $after.Dialogs[0].ToInt64() -ne $dialog.Hwnd){throw 'Unexpected modal after exact native folder action.'}
        if($null -eq (Read-ConflictRoot $initial.Hwnd)){throw 'Retained Manager root changed during folder action.'}
        Write-Host "NATIVE_CONFLICT_DIALOG stage=$script:conflictDialogStage nativeActionOnce=True"
    }catch{
        $probe=$script:folderNativeProbe
        if($null -ne $probe){Write-Host "NATIVE_CONFLICT_DIAG firstComplete=$($probe.FirstComplete) secondComplete=$($probe.SecondComplete) firstPositive=$($probe.FirstPositive) secondPositive=$($probe.SecondPositive) firstAffirmative=$($probe.FirstAffirmative) secondAffirmative=$($probe.SecondAffirmative) firstCancel=$($probe.FirstCancel) secondCancel=$($probe.SecondCancel) stable=$($probe.Stable)"}
        throw
    }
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
using System.Collections.Generic;
using System.Text;
using System.Runtime.InteropServices;
public static class GgeOwnedConflictDialog {
    private delegate bool EnumProc(IntPtr hwnd, IntPtr param);
    [DllImport("user32.dll", ExactSpelling=true, SetLastError=true)] [return: MarshalAs(UnmanagedType.Bool)] static extern bool EnumWindows(EnumProc callback, IntPtr param);
    [DllImport("user32.dll", ExactSpelling=true)] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll", ExactSpelling=true)] [return: MarshalAs(UnmanagedType.Bool)] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll", ExactSpelling=true)] [return: MarshalAs(UnmanagedType.Bool)] static extern bool IsWindowEnabled(IntPtr hwnd);
    [DllImport("user32.dll", ExactSpelling=true)] [return: MarshalAs(UnmanagedType.Bool)] static extern bool IsChild(IntPtr parent, IntPtr child);
    [DllImport("user32.dll", ExactSpelling=true)] static extern IntPtr GetWindow(IntPtr hwnd, uint command);
    [DllImport("user32.dll", ExactSpelling=true)] static extern IntPtr GetParent(IntPtr hwnd);
    [DllImport("user32.dll", ExactSpelling=true)] static extern IntPtr GetDlgItem(IntPtr hwnd, int id);
    [DllImport("user32.dll", ExactSpelling=true)] static extern int GetDlgCtrlID(IntPtr hwnd);
    [DllImport("user32.dll", CharSet=CharSet.Unicode, ExactSpelling=true)] static extern int GetClassNameW(IntPtr hwnd, StringBuilder name, int maximum);
    [DllImport("user32.dll", EntryPoint="SendMessageTimeoutW", ExactSpelling=true)] static extern IntPtr QueryMessage(IntPtr hwnd, uint msg, UIntPtr wparam, IntPtr lparam, uint flags, uint timeout, out UIntPtr result);
    [DllImport("user32.dll", EntryPoint="SendMessageTimeoutW", CharSet=CharSet.Unicode, ExactSpelling=true)] static extern IntPtr QueryText(IntPtr hwnd, uint msg, UIntPtr wparam, StringBuilder lparam, uint flags, uint timeout, out UIntPtr result);
    [DllImport("user32.dll", ExactSpelling=true, SetLastError=true)] [return: MarshalAs(UnmanagedType.Bool)] static extern bool EnumChildWindows(IntPtr parent,EnumProc callback,IntPtr param);
    [DllImport("user32.dll", ExactSpelling=true, SetLastError=true, EntryPoint="GetWindowLongPtrW")] static extern IntPtr GetWindowLongPtr(IntPtr hwnd,int index);
    [DllImport("user32.dll", ExactSpelling=true)] static extern IntPtr GetNextDlgTabItem(IntPtr dialog,IntPtr control,[MarshalAs(UnmanagedType.Bool)] bool previous);
    const uint QueryFlags=0x23; // SMTO_BLOCK|SMTO_ABORTIFHUNG|SMTO_ERRORONEXIT
    const uint TabStop=0x10000, Group=0x20000, EditReadOnly=0x800, EditPassword=0x20, EditMultiline=4;
    static bool Owns(IntPtr hwnd,uint pid) { uint actual; return hwnd!=IntPtr.Zero && pid!=0 && GetWindowThreadProcessId(hwnd,out actual)!=0 && actual==pid; }
    static string Kind(IntPtr hwnd) {
        var name=new StringBuilder(32); int n=GetClassNameW(hwnd,name,name.Capacity);
        if(n<=0) return "unavailable";
        string s=name.ToString();
        switch(s) { case "#32770": return "dialog"; case "Button": return "button"; case "Edit": return "edit"; case "Static": return "static"; case "ComboBox": return "combo"; case "ComboBoxEx32": return "comboex"; case "DirectUIHWND": return "directui"; default:return "other"; }
    }
    public static bool Modal(IntPtr hwnd,IntPtr owner,uint pid) {
        return hwnd!=owner && Owns(owner,pid) && IsWindowVisible(owner) && Owns(hwnd,pid) && IsWindowVisible(hwnd) && GetWindow(hwnd,4)==owner && Kind(hwnd)=="dialog";
    }
    [DllImport("user32.dll", ExactSpelling=true)] static extern IntPtr GetForegroundWindow();
    // Only compare the observed foreground HWND with our own retained modal;
    // never query or interact with whatever other foreground HWND may exist.
    public static bool Foreground(IntPtr modal,IntPtr owner,uint pid) {
        return Modal(modal,owner,pid)&&GetForegroundWindow()==modal&&Modal(modal,owner,pid);
    }
    public sealed class ModalObservation {
        public int SamePid {get;internal set;} public int Visible {get;internal set;} public int Direct {get;internal set;}
        public bool Complete {get;internal set;} public IntPtr[] Dialogs {get;internal set;}
    }
    public static ModalObservation Observe(uint pid,IntPtr owner) {
        var r=new ModalObservation(); var found=new List<IntPtr>();
        if(!Owns(owner,pid)||!IsWindowVisible(owner)){r.Dialogs=found.ToArray();return r;}
        EnumProc callback=(hwnd,param)=>{
            if(!Owns(hwnd,pid))return true;
            if(++r.SamePid>128)return false;
            if(!IsWindowVisible(hwnd))return true;
            if(++r.Visible>16)return false;
            if(Modal(hwnd,owner,pid)){++r.Direct;found.Add(hwnd);}
            return true;
        };
        r.Complete=EnumWindows(callback,IntPtr.Zero)&&Owns(owner,pid)&&IsWindowVisible(owner);
        r.Dialogs=found.ToArray(); return r;
    }
    static int BoundId(int id) { return id>=0 && id<=65535?id:-1; }
    public sealed class ChildObservation {
        public bool Present {get;internal set;} public bool Exact {get;internal set;} public bool Direct {get;internal set;} public bool Visible {get;internal set;} public bool Enabled {get;internal set;}
        public int Id {get;internal set;} public string Class {get;internal set;} public int ParentId {get;internal set;} public string ParentClass {get;internal set;}
    }
    public static ChildObservation Child(IntPtr hwnd,IntPtr modal,IntPtr owner,uint pid) {
        var r=new ChildObservation{Present=hwnd!=IntPtr.Zero,Class="unavailable",ParentClass="unavailable",Id=-1,ParentId=-1};
        if(!Modal(modal,owner,pid)||!Owns(hwnd,pid)||!IsChild(modal,hwnd))return r;
        var parent=GetParent(hwnd);
        r.Direct=parent==modal; r.Class=Kind(hwnd); r.Id=BoundId(GetDlgCtrlID(hwnd)); r.Visible=IsWindowVisible(hwnd);r.Enabled=IsWindowEnabled(hwnd);
        if(Owns(parent,pid)&&(parent==modal||IsChild(modal,parent))){r.ParentClass=Kind(parent);r.ParentId=BoundId(GetDlgCtrlID(parent));}
        r.Exact=Modal(modal,owner,pid)&&Owns(hwnd,pid)&&IsChild(modal,hwnd)&&GetParent(hwnd)==parent;
        return r;
    }
    public sealed class DefaultObservation {
        public bool QueryOk {get;internal set;} public bool HasDefault {get;internal set;} public int Id {get;internal set;}
        public IntPtr IdOkHwnd {get;internal set;}
    }
    public static DefaultObservation Default(IntPtr modal,IntPtr owner,uint pid) {
        var r=new DefaultObservation{Id=-1};
        if(!Modal(modal,owner,pid))return r;
        UIntPtr result;
        // DM_GETDEFID, documented read-only default pushbutton query. Parameters zero.
        r.QueryOk=QueryMessage(modal,0x400,UIntPtr.Zero,IntPtr.Zero,QueryFlags,500,out result)!=IntPtr.Zero&&Modal(modal,owner,pid);
        if(r.QueryOk){ulong value=result.ToUInt64();r.HasDefault=((value>>16)&0xffff)==0x534b;r.Id=r.HasDefault?(int)(value&0xffff):-1;}
        if(Modal(modal,owner,pid))r.IdOkHwnd=GetDlgItem(modal,1); // documented IDOK; observation, never command
        return r;
    }
    // Only actual ordinary native static captions, NOT file-name Edit values.
    // The returned string stays in-process and is compared to closed literals.
    public static string Caption(IntPtr hwnd,IntPtr modal,IntPtr owner,uint pid,string requiredKind) {
        var before=Child(hwnd,modal,owner,pid);
        if(!before.Exact||!before.Visible||before.Class!=requiredKind||(requiredKind!="button"&&requiredKind!="static"))return null;
        var buffer=new StringBuilder(128);UIntPtr result;
        if(QueryText(hwnd,0x000d,(UIntPtr)128,buffer,QueryFlags,500,out result)==IntPtr.Zero||result.ToUInt64()>=127||result.ToUInt64()!=(ulong)buffer.Length)return null;
        var after=Child(hwnd,modal,owner,pid);
        if(!after.Exact||!after.Visible||after.Class!=before.Class||after.Id!=before.Id||after.ParentId!=before.ParentId)return null;
        return buffer.ToString();
    }

    // Microsoft's documented Win32 accessibility naming rule searches
    // reverse tab order (GW_HWNDPREV) for the first Static, stopping at
    // WS_GROUP|WS_TABSTOP. Also require the actual forward visible enabled
    // tab target to match; no "the only edit" or historical ID assumption.
    // https://learn.microsoft.com/en-us/windows/win32/winauto/providing-the-name-property
    // https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getnextdlgtabitem
    // The edt1/cmb13/stc3 identifiers documented for OLD Explorer-style
    // dialogs are corroborative only; modern IFileDialog need not use them.
    static bool Style(IntPtr hwnd,out uint style) {
        var actual=GetWindowLongPtr(hwnd,-16); style=unchecked((uint)actual.ToInt64());
        return actual!=IntPtr.Zero;
    }
    static bool Depth(IntPtr hwnd,IntPtr modal,IntPtr owner,uint pid) {
        if(!Modal(modal,owner,pid)||!Owns(hwnd,pid)||!IsChild(modal,hwnd))return false;
        var seen=new HashSet<IntPtr>();
        for(int i=0;i<16;++i){
            if(!Owns(hwnd,pid)||!seen.Add(hwnd)||!IsChild(modal,hwnd))return false;
            hwnd=GetParent(hwnd);if(hwnd==modal)return Modal(modal,owner,pid);
        }
        return false;
    }
    static bool ActiveChild(IntPtr hwnd,IntPtr modal,IntPtr owner,uint pid,string kind) {
        return Depth(hwnd,modal,owner,pid)&&Kind(hwnd)==kind&&IsWindowVisible(hwnd)&&IsWindowEnabled(hwnd);
    }

    // Actual folder witness: twice-positive direct ordinary Edit under the
    // foreground #32770 itself, known Folder Static (not a historical ID),
    // exact forward native tab stop. Do not use the file-dialog ComboBoxEx
    // route or a generic unnamed Edit fallback for this distinct mode.
    static bool FolderCaption(string caption) {
        switch(caption) {
            case "Folder:": case "Folder": case "Folder name:": case "Folder name":
            case "&Folder:": case "&Folder": case "Folder &name:": case "Folder &name":
            case "&Folder name:": case "&Folder name": return true;
            default:return false;
        }
    }
    static bool UniqueForeground(IntPtr modal,IntPtr owner,uint pid) {
        if(!Foreground(modal,owner,pid))return false;
        var seen=Observe(pid,owner);
        return seen.Complete&&seen.Dialogs.Length==1&&seen.Dialogs[0]==modal&&Foreground(modal,owner,pid);
    }
    static bool DirectWritableEdit(IntPtr edit,IntPtr modal,IntPtr owner,uint pid) {
        uint style;
        return ActiveChild(edit,modal,owner,pid,"edit")&&GetParent(edit)==modal&&Style(edit,out style)&&
            (style&(EditReadOnly|EditPassword|EditMultiline))==0&&(style&TabStop)!=0;
    }
    public sealed class Field {
        public IntPtr Edit {get;internal set;} public IntPtr Label {get;internal set;} public IntPtr Forward {get;internal set;}
        public int EditId {get;internal set;} public int LabelId {get;internal set;}
        public bool DirectWritable {get;internal set;} public bool ExactStatic {get;internal set;} public bool FolderLabel {get;internal set;}
        public bool ForwardExact {get;internal set;} public bool Positive {get;internal set;}
    }
    static Field ObserveField(IntPtr edit,IntPtr modal,IntPtr owner,uint pid) {
        var r=new Field{Edit=edit,EditId=-1,LabelId=-1};
        var metadata=Child(edit,modal,owner,pid);r.EditId=metadata.Id;
        r.DirectWritable=metadata.Exact&&metadata.Direct&&DirectWritableEdit(edit,modal,owner,pid);
        if(!r.DirectWritable)return r;
        // Official Win32 accessibility naming: reverse GW_HWNDPREV until
        // first STATIC or WS_GROUP|WS_TABSTOP boundary; forward tab must
        // independently return this exact visible enabled ordinary Edit.
        // https://learn.microsoft.com/en-us/windows/win32/winauto/providing-the-name-property
        // https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getnextdlgtabitem
        var sibling=edit;var seen=new HashSet<IntPtr>{edit};
        for(int i=0;i<128;++i){
            sibling=GetWindow(sibling,3);
            if(sibling==IntPtr.Zero||!seen.Add(sibling)||!Depth(sibling,modal,owner,pid)||GetParent(sibling)!=modal)return r;
            if(Kind(sibling)=="static"){
                r.Label=sibling;var label=Child(sibling,modal,owner,pid);r.LabelId=label.Id;
                r.ExactStatic=label.Exact&&label.Direct&&label.Visible&&label.Class=="static";
                r.FolderLabel=r.ExactStatic&&FolderCaption(Caption(sibling,modal,owner,pid,"static"));
                if(!r.FolderLabel)return r;
                r.Forward=GetNextDlgTabItem(modal,sibling,false);
                r.ForwardExact=r.Forward==edit&&DirectWritableEdit(edit,modal,owner,pid);
                if(!r.ForwardExact)return r;
                r.Positive=Foreground(modal,owner,pid)&&DirectWritableEdit(edit,modal,owner,pid)&&
                    GetParent(sibling)==modal&&Depth(sibling,modal,owner,pid)&&
                    GetNextDlgTabItem(modal,sibling,false)==edit&&FolderCaption(Caption(sibling,modal,owner,pid,"static"))&&
                    BoundId(GetDlgCtrlID(edit))==r.EditId&&BoundId(GetDlgCtrlID(sibling))==r.LabelId;
                return r;
            }
            uint siblingStyle;if(!Style(sibling,out siblingStyle)||(siblingStyle&(Group|TabStop))==(Group|TabStop))return r;
        }
        return r;
    }
    public sealed class FieldScan {
        public int Visited {get;internal set;} public bool Complete {get;internal set;} public Field[] Positive {get;internal set;}
    }
    static FieldScan ScanFields(IntPtr modal,IntPtr owner,uint pid) {
        var r=new FieldScan();var positive=new List<Field>();var candidates=new List<IntPtr>();var seen=new HashSet<IntPtr>();bool bounded=true;
        if(UniqueForeground(modal,owner,pid)){
            EnumProc callback=(hwnd,param)=>{
                if(++r.Visited>128||!seen.Add(hwnd)||!Depth(hwnd,modal,owner,pid)){bounded=false;return false;}
                if(Kind(hwnd)=="edit"&&GetParent(hwnd)==modal)candidates.Add(hwnd);
                return true;
            };
            EnumChildWindows(modal,callback,IntPtr.Zero);
            r.Complete=bounded&&r.Visited>0&&UniqueForeground(modal,owner,pid);
            if(r.Complete){
                foreach(var edit in candidates){
                    if(!Depth(edit,modal,owner,pid)||GetParent(edit)!=modal){r.Complete=false;break;}
                    var field=ObserveField(edit,modal,owner,pid);if(field.Positive)positive.Add(field);
                }
                r.Complete=r.Complete&&UniqueForeground(modal,owner,pid);
            }
        }
        r.Positive=positive.ToArray();return r;
    }
    static bool ExactField(Field f) {
        return f!=null&&f.Positive&&f.DirectWritable&&f.ExactStatic&&f.FolderLabel&&f.ForwardExact&&
            f.EditId>=0&&f.LabelId>=0&&f.Edit!=IntPtr.Zero&&f.Label!=IntPtr.Zero&&f.Edit!=f.Label&&f.Forward==f.Edit;
    }
    static bool SameField(Field a,Field b) {
        return ExactField(a)&&ExactField(b)&&a.Edit==b.Edit&&a.Label==b.Label&&a.Forward==b.Forward&&
            a.EditId==b.EditId&&a.LabelId==b.LabelId;
    }
    static IntPtr PositiveAffirmative(IntPtr modal,IntPtr owner,uint pid) {
        if(!UniqueForeground(modal,owner,pid))return IntPtr.Zero;
        var actual=Default(modal,owner,pid);var child=Child(actual.IdOkHwnd,modal,owner,pid);
        if(!actual.QueryOk||!actual.HasDefault||actual.Id!=1||!child.Exact||!child.Direct||child.Id!=1||child.Class!="button"||
            !child.Visible||!child.Enabled||Caption(actual.IdOkHwnd,modal,owner,pid,"button")!="Select GTA V folder")return IntPtr.Zero;
        var post=Child(actual.IdOkHwnd,modal,owner,pid);
        return post.Exact&&post.Direct&&post.Id==1&&post.Class=="button"&&post.Visible&&post.Enabled&&
            UniqueForeground(modal,owner,pid)&&GetDlgItem(modal,1)==actual.IdOkHwnd?actual.IdOkHwnd:IntPtr.Zero;
    }
    static bool CancelCaption(string caption) {return caption=="Cancel"||caption=="&Cancel";}
    static IntPtr PositiveCancel(IntPtr modal,IntPtr owner,uint pid) {
        if(!UniqueForeground(modal,owner,pid))return IntPtr.Zero;
        var handle=GetDlgItem(modal,2);var child=Child(handle,modal,owner,pid);
        if(!child.Exact||!child.Direct||child.Id!=2||child.Class!="button"||!child.Visible||!child.Enabled||
            !CancelCaption(Caption(handle,modal,owner,pid,"button")))return IntPtr.Zero;
        var post=Child(handle,modal,owner,pid);
        return post.Exact&&post.Direct&&post.Id==2&&post.Class=="button"&&post.Visible&&post.Enabled&&
            UniqueForeground(modal,owner,pid)&&GetDlgItem(modal,2)==handle?handle:IntPtr.Zero;
    }
    public sealed class Binding {
        internal Binding(IntPtr modal,IntPtr owner,uint pid,Field field,IntPtr affirmative,IntPtr cancel) {
            Modal=modal;Owner=owner;Pid=pid;Folder=field;Affirmative=affirmative;Cancel=cancel;
        }
        public IntPtr Modal {get;} internal IntPtr Owner {get;} internal uint Pid {get;}
        internal Field Folder {get;} internal IntPtr Affirmative {get;} internal IntPtr Cancel {get;}
    }
    public sealed class Admission {
        public bool FirstComplete {get;internal set;} public bool SecondComplete {get;internal set;}
        public int FirstPositive {get;internal set;} public int SecondPositive {get;internal set;}
        public bool FirstAffirmative {get;internal set;} public bool SecondAffirmative {get;internal set;}
        public bool FirstCancel {get;internal set;} public bool SecondCancel {get;internal set;}
        public bool Stable {get;internal set;} public Binding Bound {get;internal set;}
    }
    public static Admission Qualify(IntPtr modal,IntPtr owner,uint pid) {
        var result=new Admission();
        if(!UniqueForeground(modal,owner,pid))return result;
        var okBefore=PositiveAffirmative(modal,owner,pid);result.FirstAffirmative=okBefore!=IntPtr.Zero;
        var cancelBefore=PositiveCancel(modal,owner,pid);result.FirstCancel=cancelBefore!=IntPtr.Zero;
        var first=ScanFields(modal,owner,pid);result.FirstComplete=first.Complete;result.FirstPositive=first.Positive.Length;
        var second=ScanFields(modal,owner,pid);result.SecondComplete=second.Complete;result.SecondPositive=second.Positive.Length;
        var cancelAfter=PositiveCancel(modal,owner,pid);result.SecondCancel=cancelAfter!=IntPtr.Zero;
        var okAfter=PositiveAffirmative(modal,owner,pid);result.SecondAffirmative=okAfter!=IntPtr.Zero;
        result.Stable=result.FirstAffirmative&&result.SecondAffirmative&&okBefore==okAfter&&
            result.FirstCancel&&result.SecondCancel&&cancelBefore==cancelAfter&&cancelAfter!=okAfter&&
            first.Complete&&second.Complete&&first.Positive.Length==1&&second.Positive.Length==1&&
            SameField(first.Positive[0],second.Positive[0])&&UniqueForeground(modal,owner,pid);
        if(result.Stable)result.Bound=new Binding(modal,owner,pid,second.Positive[0],okAfter,cancelAfter);
        return result;
    }
    static bool SameBinding(Binding a,Binding b) {
        return a!=null&&b!=null&&a.Modal==b.Modal&&a.Owner==b.Owner&&a.Pid==b.Pid&&
            a.Affirmative==b.Affirmative&&a.Cancel==b.Cancel&&SameField(a.Folder,b.Folder);
    }
    static bool Requalify(Binding bound) {
        return bound!=null&&SameBinding(bound,Qualify(bound.Modal,bound.Owner,bound.Pid).Bound);
    }
    static bool CurrentField(Binding bound) {
        return bound!=null&&UniqueForeground(bound.Modal,bound.Owner,bound.Pid)&&
            SameField(bound.Folder,ObserveField(bound.Folder.Edit,bound.Modal,bound.Owner,bound.Pid))&&
            UniqueForeground(bound.Modal,bound.Owner,bound.Pid);
    }
    [DllImport("user32.dll", EntryPoint="SendMessageTimeoutW", CharSet=CharSet.Unicode, ExactSpelling=true)]
    static extern IntPtr SetTextMessage(IntPtr hwnd,uint msg,UIntPtr wparam,[MarshalAs(UnmanagedType.LPWStr)] string text,uint flags,uint timeout,out UIntPtr result);
    static bool ValidFixtureText(string path) {return !String.IsNullOrEmpty(path)&&path.Length<=2048&&path.IndexOf('\0')<0;}
    static bool ReadExactFolder(Binding bound,string path) {
        if(!ValidFixtureText(path)||!CurrentField(bound))return false;
        var buffer=new StringBuilder(path.Length+2);UIntPtr result; // no matching truncated prefix
        return QueryText(bound.Folder.Edit,0x000d,(UIntPtr)buffer.Capacity,buffer,QueryFlags,1000,out result)!=IntPtr.Zero&&
            result.ToUInt64()==(ulong)path.Length&&String.Equals(buffer.ToString(),path,StringComparison.Ordinal)&&CurrentField(bound);
    }
    public static bool SetExactFolder(Binding bound,string path) {
        // Caller separately admits only the exact existing inert fixture
        // directory and checks its contents. One bounded system WM_SETTEXT.
        if(!ValidFixtureText(path)||!Requalify(bound)||!CurrentField(bound))return false;
        UIntPtr result;
        if(SetTextMessage(bound.Folder.Edit,0x000c,UIntPtr.Zero,path,QueryFlags,1000,out result)==IntPtr.Zero||result.ToUInt64()!=1)return false;
        return Requalify(bound)&&ReadExactFolder(bound,path);
    }
    static bool ClickCurrent(Binding bound,IntPtr exactButton) {
        if(!UniqueForeground(bound.Modal,bound.Owner,bound.Pid))return false;
        UIntPtr result;
        // One exact native BM_CLICK only. The modal may be destroyed on
        // success; transport is NOT app receipt. No global input or retry.
        if(QueryMessage(exactButton,0x00f5,UIntPtr.Zero,IntPtr.Zero,0x03,2000,out result)==IntPtr.Zero)return false;
        var after=Observe(bound.Pid,bound.Owner);
        return after.Complete&&(after.Dialogs.Length==0||(after.Dialogs.Length==1&&after.Dialogs[0]==bound.Modal&&Modal(bound.Modal,bound.Owner,bound.Pid)));
    }
    public static bool SelectExactFolder(Binding bound,string path) {
        if(!ValidFixtureText(path)||!Requalify(bound)||!ReadExactFolder(bound,path)||
            PositiveAffirmative(bound.Modal,bound.Owner,bound.Pid)!=bound.Affirmative||
            PositiveCancel(bound.Modal,bound.Owner,bound.Pid)!=bound.Cancel)return false;
        return ClickCurrent(bound,bound.Affirmative);
    }
    public static bool CancelExactFolder(Binding bound) {
        // Cancel does NOT read or set any folder value, even in a verified
        // field. Reobserve both native identities, then only IDCANCEL click.
        if(!Requalify(bound)||PositiveAffirmative(bound.Modal,bound.Owner,bound.Pid)!=bound.Affirmative||
            PositiveCancel(bound.Modal,bound.Owner,bound.Pid)!=bound.Cancel)return false;
        return ClickCurrent(bound,bound.Cancel);
    }
}
'@
    $target=Get-Item -LiteralPath (Join-Path $PSScriptRoot '../../../target')
    if(!$target.PSIsContainer -or ($target.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Expected ordinary hosted target root.'}
    $script:conflictFixture=New-Item -ItemType Directory -Path (Join-Path $target.FullName ('gge-conflict-ui-'+[Guid]::NewGuid().ToString('N')))
    Write-ConflictMarker 'ReShade.ini'
    $script:conflictDialogStage='select'
    Conflict-Button 'game-folder' 'Choose folder'
    Conflict-Dialog $false
    Conflict-Button 'game-candidate-0' $conflictFixture.FullName
    Assert-ConflictReport $false
    Write-ConflictMarker 'dxgi.dll'
    Conflict-Button 'game-conflicts-refresh' 'Recheck conflicts'
    Assert-ConflictReport $true # old exact Missing/one-present report cannot pass
    # Keep the second real chooser open while checking stale retirement. Even
    # cancellation may not restore the retired observation as current evidence.
    $script:conflictDialogStage='cancel'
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
    Write-Output 'PASS actual native selected read-only conflict: verified native folder controls, UIA grouped Unknown, 11 fixed rows, changed Recheck and canceled chooser retirement.'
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
        Exercise-Navigation $initial.Hwnd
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
