# Strict same-window UI Automation proof for the actual native GPUI Manager.
# No game, local preset read/write, global input, browser, or WebView profile.
[CmdletBinding(DefaultParameterSetName='Run')]
param(
    [Parameter(Mandatory,ParameterSetName='Run')][string]$Exe,
    [Parameter(ParameterSetName='Run')][switch]$ExerciseLanguage,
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
$diag=@{MaxRoots=0;Polls=0;Stale=0}
function Assert-OwnProcess {
    $process.Refresh()
    if($process.HasExited -or $process.MainModule.FileName -ine $binary.FullName){throw 'Owned native Manager process exited or identity changed.'}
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
try{
    $startupLog=New-GgeUiaStartupLog ([IO.Path]::GetTempPath())
    $process=Start-Process -FilePath $binary.FullName -PassThru -WindowStyle Normal -RedirectStandardError $startupLog.Stderr
    $initial=Wait-Receipt $false 35
    if($ExerciseLanguage){
        Assert-OwnProcess
        if(![GgeOwnedNativeWindows]::Owns([IntPtr]$initial.Hwnd,[uint32]$process.Id) -or ![GgeOwnedNativeWindows]::IsWindowVisible([IntPtr]$initial.Hwnd) -or $initial.Toggle.Current.ProcessId -ne $process.Id -or !$initial.Toggle.Current.IsEnabled){throw 'Owned language control authority changed.'}
        $initial.Toggle.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
        $english=Wait-Receipt $true 10 $initial.Hwnd
        Assert-OwnProcess
        if(![GgeOwnedNativeWindows]::Owns([IntPtr]$english.Hwnd,[uint32]$process.Id) -or ![GgeOwnedNativeWindows]::IsWindowVisible([IntPtr]$english.Hwnd) -or $english.Toggle.Current.ProcessId -ne $process.Id -or !$english.Toggle.Current.IsEnabled){throw 'Owned language control authority changed.'}
        $english.Toggle.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
        [void](Wait-Receipt $false 10 $initial.Hwnd)
        Write-Output 'PASS actual native GPUI language Invoke RU→EN→RU, same window and disconnected receipt.'
    }
    if((Get-FileHash -LiteralPath $binary.FullName -Algorithm SHA256).Hash -cne $sha){throw 'Manager EXE changed during smoke.'}
    Write-Output "PASS native GPUI Manager launch; exact version=$version; disconnected=true gameInstallDisabled=true localPresetInvokes=0 polls=$($diag.Polls) maxOwnedRoots=$($diag.MaxRoots) sha256=$sha"
}catch{
    Show-GgeUiaStartupLog $startupLog
    throw
}finally{
    if($null -ne $process){
        try{
            $process.Refresh()
            if(!$process.HasExited){
                if($process.MainModule.FileName -ine $binary.FullName){throw 'Owned process identity changed; refusing termination.'}
                $process.Kill();if(!$process.WaitForExit(5000)){throw 'Owned Manager did not exit.'}
            }
        }finally{$process.Dispose()}
    }
    Remove-GgeUiaStartupLog $startupLog
}
