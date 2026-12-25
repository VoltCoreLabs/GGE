# Mandatory actual release Setup UIA, restricted to a disposable GitHub-hosted Windows user.
# No production test-path switch, fake payload, global keyboard/focus or process-name kill.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$SetupExe,
    [Parameter(Mandatory)][string]$ManagerExe,
    [switch]$LeaveInstalledForManagerSmoke,
    [switch]$UninstallOnly
)
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
if ($env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:RUNNER_OS -cne 'Windows') {
    throw 'Actual native Setup smoke is permitted only on a GitHub-hosted Windows Actions runner.'
}
if ($LeaveInstalledForManagerSmoke -and $UninstallOnly) {throw 'Choose only one fixture phase.'}
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
# AccessKit's actual Win32 provider is activated by WM_GETOBJECT. Discover
# only verified top-level HWNDs owned by our exact process, then ask UIA for
# that HWND directly. No desktop-wide control-tree search/fallback or input.
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Runtime.InteropServices;
public static class GgeOwnedNativeWindows {
    private delegate bool EnumProc(IntPtr hwnd, IntPtr param);
    [DllImport("user32.dll", SetLastError=true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool EnumWindows(EnumProc callback, IntPtr param);
    [DllImport("user32.dll")]
    private static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool IsWindowVisible(IntPtr hwnd);
    public static bool Owns(IntPtr hwnd, uint pid) {
        uint actual;
        return hwnd != IntPtr.Zero && GetWindowThreadProcessId(hwnd, out actual) != 0 && actual == pid;
    }
    public static IntPtr[] Exact(uint pid) {
        var owned = new List<IntPtr>();
        EnumProc callback = (hwnd, param) => {
            if (Owns(hwnd, pid)) { owned.Add(hwnd); if (owned.Count > 16) return false; }
            return true;
        };
        bool completed = EnumWindows(callback, IntPtr.Zero);
        if (owned.Count > 16) throw new InvalidOperationException("Unexpected owned top-level HWND count.");
        if (!completed) throw new Win32Exception(Marshal.GetLastWin32Error());
        return owned.ToArray();
    }
}
'@
if([string]::IsNullOrWhiteSpace($env:GITHUB_WORKSPACE)){throw 'Hosted workspace required.'}
$release=Get-Item -LiteralPath (Join-Path $env:GITHUB_WORKSPACE 'target/x86_64-pc-windows-msvc/release')
if(!$release.PSIsContainer -or ($release.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Expected ordinary hosted release directory.'}
function Built([string]$Path,[string]$Name){
    $file=Get-Item -LiteralPath $Path
    if($file.PSIsContainer -or $file.Name -cne $Name -or $file.Length -le 0 -or
       $file.Directory.FullName -ine $release.FullName -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){
        throw "Expected actual release artifact $Name in exact hosted build directory."
    }
    return $file
}
$setup=Built $SetupExe 'Setup.exe'
$manager=Built $ManagerExe 'gge-manager.exe'
$setupHash=(Get-FileHash -LiteralPath $setup.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
$managerHash=(Get-FileHash -LiteralPath $manager.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
function Cargo-Version([string]$path){
    $match=[regex]::Match((Get-Content -Raw -LiteralPath $path),'(?m)^version = "(?<v>[0-9]+\.[0-9]+\.[0-9]+)"$')
    if(!$match.Success){throw 'Exact Cargo package version missing.'}
    return $match.Groups['v'].Value
}
$version=Cargo-Version (Join-Path $PSScriptRoot '../../manager/Cargo.toml')
$setupVersion=Cargo-Version (Join-Path $PSScriptRoot '../Cargo.toml')
if($version -cne $setupVersion){throw 'Manager/Setup Cargo version mismatch.'}
$parts=@($version.Split('.')|ForEach-Object{[UInt16]$_})
function Verify-PE($file,[string]$product,[string]$original,[string]$textVersion){
    $info=$file.VersionInfo
    if($info.ProductName -cne $product -or $info.OriginalFilename -cne $original -or
       $info.FileVersion -cne $textVersion -or $info.ProductVersion -cne $textVersion -or
       $info.FileMajorPart -ne $parts[0] -or $info.FileMinorPart -ne $parts[1] -or $info.FileBuildPart -ne $parts[2] -or $info.FilePrivatePart -ne 0 -or
       $info.ProductMajorPart -ne $parts[0] -or $info.ProductMinorPart -ne $parts[1] -or $info.ProductBuildPart -ne $parts[2] -or $info.ProductPrivatePart -ne 0){
        throw "Exact native PE identity/version mismatch for $original."
    }
}
Verify-PE $manager 'GGE Manager' 'gge-manager.exe' "$version.0"
Verify-PE $setup 'GGE Manager Setup' 'Setup.exe' "$version.0"
# Read the actual embedded PE manifest through the genuine Windows SDK tool.
function Find-Mt {
    $known=Get-Command mt.exe -CommandType Application -ErrorAction SilentlyContinue
    if($null -ne $known){
        $item=Get-Item -LiteralPath $known.Source
        if(!$item.PSIsContainer -and $item.Name -ieq 'mt.exe' -and ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -eq 0){return $item.FullName}
    }
    $kits=Join-Path ${env:ProgramFiles(x86)} 'Windows Kits/10/bin'
    if(!(Test-Path -LiteralPath $kits)){throw 'Windows SDK manifest tool unavailable.'}
    $installed=@(Get-ChildItem -LiteralPath $kits -Directory | Where-Object { $_.Name -match '^\d+\.\d+\.\d+\.\d+$' } | Sort-Object {[version]$_.Name} -Descending)
    foreach($sdk in $installed){
        $path=Join-Path $sdk.FullName 'x64/mt.exe'
        if(Test-Path -LiteralPath $path){$item=Get-Item -LiteralPath $path;if(!$item.PSIsContainer -and ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -eq 0){return $item.FullName}}
    }
    throw 'Required actual x64 Windows SDK mt.exe unavailable.'
}
function Assert-InvokerManifest($file,[string]$mt,[string]$workspace){
    $manifestPath=Join-Path $workspace ($file.Name+'.manifest')
    if(Test-Path -LiteralPath $manifestPath){throw 'Manifest output collision.'}
    & $mt '-nologo' "-inputresource:$($file.FullName);#1" "-out:$manifestPath"
    if($LASTEXITCODE -ne 0){throw "Actual embedded manifest extraction failed for $($file.Name)."}
    $item=Get-Item -LiteralPath $manifestPath
    if($item.PSIsContainer -or $item.Length -le 0 -or $item.Length -gt 256KB -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Unexpected extracted manifest.'}
    $settings=[Xml.XmlReaderSettings]::new()
    $settings.DtdProcessing=[Xml.DtdProcessing]::Prohibit
    $settings.XmlResolver=$null
    $reader=[Xml.XmlReader]::Create($item.FullName,$settings)
    try{
        $document=[Xml.XmlDocument]::new();$document.XmlResolver=$null;$document.Load($reader)
        $levels=$document.SelectNodes("//*[local-name()='requestedExecutionLevel' and namespace-uri()='urn:schemas-microsoft-com:asm.v3']")
        if($levels.Count -ne 1 -or $levels[0].GetAttribute('level') -cne 'asInvoker' -or $levels[0].GetAttribute('uiAccess') -cne 'false'){
            throw "Expected actual manifest asInvoker/uiAccess=false: $($file.Name)."
        }
    }finally{$reader.Dispose()}
    Remove-Item -LiteralPath $item.FullName
}
if([string]::IsNullOrWhiteSpace($env:RUNNER_TEMP)){throw 'Hosted runner temp unavailable.'}
$temp=Get-Item -LiteralPath $env:RUNNER_TEMP
if(!$temp.PSIsContainer -or ($temp.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Expected ordinary hosted temp root.'}
$manifestWork=Join-Path $temp.FullName ('gge-setup-manifests-'+[guid]::NewGuid().ToString('N'))
if(Test-Path -LiteralPath $manifestWork){throw 'Manifest fixture directory collision.'}
[void][IO.Directory]::CreateDirectory($manifestWork)
$mt=Find-Mt
Assert-InvokerManifest $manager $mt $manifestWork
Assert-InvokerManifest $setup $mt $manifestWork
[IO.Directory]::Delete($manifestWork,$false)
Write-Output 'PASS actual embedded Manager/Setup PE manifests: asInvoker, uiAccess=false.'
$local=[Environment]::GetFolderPath('LocalApplicationData')
$programs=[Environment]::GetFolderPath('Programs')
if([string]::IsNullOrWhiteSpace($local) -or [string]::IsNullOrWhiteSpace($programs)){throw 'Known folders unavailable.'}
$installedRoot=Join-Path $local 'VoltCoreLabs.GGE.NativeSetup'
$installedManager=Join-Path $installedRoot 'Manager\gge-manager.exe'
$maintenance=Join-Path $installedRoot 'Maintenance\Setup.exe'
$shortcut=Join-Path $programs 'GGE Manager.lnk'
$arp='HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\VoltCoreLabs.GGE.NativeManager'
$legacyArp='HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\GGE Manager'
$legacyId='HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\io.voltcorelabs.gge.manager'
$profiles=Join-Path $local 'io.voltcorelabs.gge.manager'
$sentinel=Join-Path $local 'GGE-Native-Setup-CI-Foreign-Sentinel.bin'
$sentinelExisting=[Text.Encoding]::UTF8.GetBytes('GGE hosted Setup foreign sentinel v2 existing-profile')
$sentinelCreated=[Text.Encoding]::UTF8.GetBytes('GGE hosted Setup foreign sentinel v2 created-profile')
$profileSentinel=Join-Path $profiles 'GGE-Native-Setup-CI-Profile-Sentinel.bin'
$profileBytes=[Text.Encoding]::UTF8.GetBytes('GGE hosted Setup explicit profile sentinel v1')
$script:profileCreated=$false
$desc=[Windows.Automation.TreeScope]::Descendants
$script:setupProcess=$null
$script:setupPath=$null
$script:setupHwnd=[long]0
$script:managerProcess=$null
$timer=[Diagnostics.Stopwatch]::StartNew()
function Budget {if($timer.Elapsed.TotalSeconds -gt 420){throw 'Native Setup fixture exceeded its bounded hosted time.'}}
function ExactHash([string]$Path,[string]$Expected){
    $item=Get-Item -LiteralPath $Path
    if($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Expected ordinary exact owned artifact.'}
    if((Get-FileHash -LiteralPath $item.FullName -Algorithm SHA256).Hash.ToLowerInvariant() -cne $Expected){throw 'Artifact bytes mismatch.'}
}
function ExactFixtureBytes([string]$path,[byte[]]$expected){
    $item=Get-Item -LiteralPath $path
    if($item.PSIsContainer -or $item.Length -ne $expected.Length -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Fixture sentinel substituted.'}
    $actual=[IO.File]::ReadAllBytes($item.FullName)
    if([Convert]::ToBase64String($actual) -cne [Convert]::ToBase64String($expected)){throw 'Fixture sentinel modified.'}
}
function SentinelCheck{
    $expected=if($script:profileCreated){$sentinelCreated}else{$sentinelExisting}
    ExactFixtureBytes $sentinel $expected
    if($script:profileCreated){
        $root=Get-Item -LiteralPath $profiles
        if(!$root.PSIsContainer -or ($root.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Fixture profile root substituted.'}
        ExactFixtureBytes $profileSentinel $profileBytes
    }
}
function Write-ExactFixture([string]$path,[byte[]]$bytes){
    $stream=[IO.File]::Open($path,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
    try{$stream.Write($bytes,0,$bytes.Length);$stream.Flush($true)}finally{$stream.Dispose()}
}
function Start-FixtureSentinels{
    $script:profileCreated=!(Test-Path -LiteralPath $profiles)
    if(!$script:profileCreated){
        $existing=Get-Item -LiteralPath $profiles
        if(!$existing.PSIsContainer -or ($existing.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Existing profile root is not an ordinary directory.'}
        if(Test-Path -LiteralPath $profileSentinel){throw 'Hosted profile sentinel collision; refusing existing data.'}
    }
    if($script:profileCreated){
        # Fresh hosted fixture only: create one explicit profile witness, never
        # initialize/overwrite a real catalogue or traverse linked paths.
        [void][IO.Directory]::CreateDirectory($profiles)
        $root=Get-Item -LiteralPath $profiles
        if(!$root.PSIsContainer -or ($root.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Fixture profile path refused.'}
        Write-ExactFixture $profileSentinel $profileBytes
    }
    $expected=if($script:profileCreated){$sentinelCreated}else{$sentinelExisting}
    Write-ExactFixture $sentinel $expected
    SentinelCheck
}
function Reopen-FixtureSentinels{
    $item=Get-Item -LiteralPath $sentinel
    if($item.PSIsContainer -or $item.Length -gt 256 -or $item.Length -le 0 -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Foreign fixture sentinel substituted.'}
    $value=[Convert]::ToBase64String([IO.File]::ReadAllBytes($item.FullName))
    if($value -ceq [Convert]::ToBase64String($sentinelCreated)){$script:profileCreated=$true}
    elseif($value -ceq [Convert]::ToBase64String($sentinelExisting)){$script:profileCreated=$false}
    else{throw 'Unexpected fixture sentinel bytes.'}
    SentinelCheck
}
function Remove-FixtureSentinels{
    SentinelCheck
    if($script:profileCreated){
        # Only the exact fixture-created file, and only the directory we
        # created if it is now empty. Never recursively delete profile data.
        Remove-Item -LiteralPath $profileSentinel
        $root=Get-Item -LiteralPath $profiles
        if(!$root.PSIsContainer -or ($root.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Fixture profile root substituted.'}
        if(@(Get-ChildItem -LiteralPath $root.FullName -Force).Count -eq 0){[IO.Directory]::Delete($root.FullName,$false)}
    }
    Remove-Item -LiteralPath $sentinel
}
function SnapshotProfile{
    if(!(Test-Path -LiteralPath $profiles)){return @('<absent>')}
    $base=Get-Item -LiteralPath $profiles
    if(!$base.PSIsContainer -or ($base.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Unexpected profile root, no traversal.'}
    $result=[Collections.Generic.List[string]]::new()
    $pending=[Collections.Generic.Stack[IO.DirectoryInfo]]::new();$pending.Push($base)
    [long]$total=0
    while($pending.Count -gt 0){
        $dir=$pending.Pop()
        foreach($item in Get-ChildItem -LiteralPath $dir.FullName -Force){
            if($result.Count -ge 2048 -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Profile fixture exceeds bounds or has a reparse point.'}
            $rel=$item.FullName.Substring($base.FullName.Length+1)
            if($item.PSIsContainer){$result.Add("D $rel");$pending.Push($item)}
            else{
                $total += $item.Length
                if($item.Length -gt 16MB -or $total -gt 64MB){throw 'Profile fixture exceeds bounded observation.'}
                $result.Add("F $rel $($item.Length) $((Get-FileHash -LiteralPath $item.FullName -Algorithm SHA256).Hash)")
            }
        }
    }
    return @('<present>')+@($result|Sort-Object -CaseSensitive)
}
function SameProfile($before){
    $after=@(SnapshotProfile)
    if($before.Count -ne $after.Count -or [string]::Join([Environment]::NewLine,$before) -cne [string]::Join([Environment]::NewLine,$after)){throw 'Setup changed existing profile/cache data.'}
}
function Assert-Process($process,[string]$path){
    $process.Refresh()
    if($process.HasExited){throw "Owned process exited prematurely ($($process.ExitCode))."}
    if($process.MainModule.FileName -ine $path){throw 'Owned process identity mismatch.'}
}
function Stop-Owned($process,[string]$path){
    if($null -eq $process){return}
    try{
        $process.Refresh()
        if(!$process.HasExited){
            if($process.MainModule.FileName -ine $path){throw 'Refuse termination of substituted PID.'}
            [void]$process.CloseMainWindow()
            if(!$process.WaitForExit(5000)){
                if($process.MainModule.FileName -ine $path){throw 'Refuse termination of substituted PID.'}
                $process.Kill()
                if(!$process.WaitForExit(5000)){throw 'Owned process failed to exit.'}
            }
        }
    }finally{$process.Dispose()}
}
function Start-Setup([string]$path,[switch]$Uninstall){
    if($null -ne $script:setupProcess){Stop-Owned $script:setupProcess $script:setupPath;$script:setupProcess=$null}
    ExactHash $path $setupHash
    $script:setupPath=$path
    $script:setupHwnd=[long]0
    if($Uninstall){$script:setupProcess=Start-Process -FilePath $path -ArgumentList '--uninstall' -PassThru}
    else{$script:setupProcess=Start-Process -FilePath $path -PassThru}
}
function IdCondition([string]$id){
    return [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::AutomationIdProperty,$id)
}
function DocumentCondition([string]$id){
    return [Windows.Automation.AndCondition]::new([Windows.Automation.Condition[]]@(
        (IdCondition $id),
        [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ControlTypeProperty,[Windows.Automation.ControlType]::Document)
    ))
}
function Exact-Control($scope,[string]$id,[string]$name){
    $items=$scope.FindAll($desc,(IdCondition $id))
    if($items.Count -gt 1){throw "Ambiguous owned native control $id"}
    if($items.Count -eq 1 -and ([string]::IsNullOrEmpty($name) -or $items[0].Current.Name -ceq $name)){return $items[0]}
    return $null
}
# Exact already-owned visible top-level window, no inferred candidate.
function Get-OwnedUiaRoots($process,[string]$path,[long]$expectedHwnd=0){
    Assert-Process $process $path
    foreach($native in [GgeOwnedNativeWindows]::Exact([uint32]$process.Id)){
        $hwnd=$native.ToInt64()
        if($hwnd -eq 0 -or ($expectedHwnd -ne 0 -and $hwnd -ne $expectedHwnd) -or
           ![GgeOwnedNativeWindows]::IsWindowVisible($native) -or
           ![GgeOwnedNativeWindows]::Owns($native,[uint32]$process.Id)){continue}
        try{
            $root=[Windows.Automation.AutomationElement]::FromHandle($native)
            if($null -eq $root -or $root.Current.ProcessId -ne $process.Id -or
               [long]$root.Current.NativeWindowHandle -ne $hwnd -or
               ![GgeOwnedNativeWindows]::Owns($native,[uint32]$process.Id)){continue}
            [pscustomobject]@{Hwnd=$hwnd;Root=$root}
        }catch [Windows.Automation.ElementNotAvailableException]{}
    }
}
function Find-OwnedDocument($root,[string]$id){
    $docs=@()
    # The HWND provider can itself be the exact Document; otherwise descendants
    # must name the same exact role and stable AutomationId as the prior gate.
    if($root.Current.AutomationId -ceq $id -and $root.Current.ControlType -eq [Windows.Automation.ControlType]::Document){$docs+= $root}
    $docs+=@($root.FindAll($desc,(DocumentCondition $id)))
    if($docs.Count -gt 1){throw "Ambiguous owned native Document $id"}
    if($docs.Count -eq 1){return $docs[0]}
    return $null
}
# Diagnostic observations are not acceptance. Only exact owned HWNDs/owned
# nodes, bounded count/depth/time, no screenshots/global input/private paths.
function Show-OwnedUiaFailure($process,[string]$path,[long]$expectedHwnd,[string]$target){
    try{
        Assert-Process $process $path
        $nativeWindows=@([GgeOwnedNativeWindows]::Exact([uint32]$process.Id))
        Write-Host "UIA_DIAG target=$target pid=$($process.Id) mainHwnd=$($process.MainWindowHandle.ToInt64()) expectedHwnd=$expectedHwnd responding=$($process.Responding) ownedTopLevel=$($nativeWindows.Count)"
        $walker=[Windows.Automation.TreeWalker]::RawViewWalker
        $clock=[Diagnostics.Stopwatch]::StartNew()
        $observed=0
        foreach($native in $nativeWindows){
            if($clock.Elapsed.TotalSeconds -gt 5 -or $observed -ge 96){break}
            if(![GgeOwnedNativeWindows]::Owns($native,[uint32]$process.Id)){continue}
            Write-Host "UIA_DIAG hwnd=$($native.ToInt64()) visible=$([GgeOwnedNativeWindows]::IsWindowVisible($native))"
            try{
                $root=[Windows.Automation.AutomationElement]::FromHandle($native)
                if($null -eq $root){Write-Host 'UIA_DIAG provider=null';continue}
                $queue=[Collections.Generic.Queue[object]]::new()
                $queue.Enqueue([pscustomobject]@{Node=$root;Depth=0})
                while($queue.Count -gt 0 -and $observed -lt 96 -and $clock.Elapsed.TotalSeconds -lt 5){
                    $entry=$queue.Dequeue();$node=$entry.Node
                    if($node.Current.ProcessId -ne $process.Id){continue}
                    $observed++
                    $id=[string]$node.Current.AutomationId
                    $role=[string]$node.Current.ControlType.ProgrammaticName
                    $name='<omitted>'
                    # Only own status and fixed role/label controls; actual
                    # location, package data and arbitrary text are not emitted.
                    if($id -cin @('setup-root','setup-main','setup-status','setup-install','setup-refresh','manager-main','engine-status','lab-status','preset-status') -or
                       $node.Current.ControlType -eq [Windows.Automation.ControlType]::StatusBar){
                        $name=[string]$node.Current.Name
                        $name=$name -replace '[\r\n\t]',' '
                        if($name.Length -gt 256){$name=$name.Substring(0,256)}
                    }
                    if($id.Length -gt 128){$id=$id.Substring(0,128)}
                    $id=$id -replace '[\r\n\t]',' '
                    Write-Host "UIA_DIAG depth=$($entry.Depth) nodeHwnd=$($node.Current.NativeWindowHandle) role=$role id=$id enabled=$($node.Current.IsEnabled) offscreen=$($node.Current.IsOffscreen) name=$name"
                    if($entry.Depth -ge 10){continue}
                    $child=$walker.GetFirstChild($node);$siblings=0
                    while($null -ne $child -and $siblings -lt 32 -and $queue.Count -lt 96 -and $clock.Elapsed.TotalSeconds -lt 5){
                        $queue.Enqueue([pscustomobject]@{Node=$child;Depth=$entry.Depth+1})
                        $child=$walker.GetNextSibling($child);$siblings++
                    }
                }
            }catch{Write-Host "UIA_DIAG provider exception=$($_.Exception.GetType().FullName)"}
        }
        Write-Host "UIA_DIAG totalOwnedNodes=$observed elapsedMs=$($clock.ElapsedMilliseconds)"
    }catch{Write-Host "UIA_DIAG unavailable=$($_.Exception.GetType().FullName)"}
}
function Find-Control([string]$id,[string]$name,[switch]$Enabled,[int]$seconds=90){
    $end=[Diagnostics.Stopwatch]::StartNew()
    do{
        Budget;Assert-Process $script:setupProcess $script:setupPath
        try{
            $roots=@(Get-OwnedUiaRoots $script:setupProcess $script:setupPath $script:setupHwnd)
            $matches=@()
            foreach($candidate in $roots){
                $root=$candidate.Root
                $hwnd=$candidate.Hwnd
                $doc=Find-OwnedDocument $root 'setup-main'
                if($null -eq $doc){continue}
                # Language controls live in the header of this same window.
                $scope=if($id.StartsWith('setup-language-',[StringComparison]::Ordinal)){$root}else{$doc}
                $element=Exact-Control $scope $id $name
                if($null -ne $element -and $element.Current.ProcessId -eq $script:setupProcess.Id -and
                   (!$Enabled -or $element.Current.IsEnabled)){
                    $matches+=[pscustomobject]@{Hwnd=$hwnd;Element=$element}
                }
            }
            if($matches.Count -gt 1){throw "Ambiguous owned Setup control $id"}
            if($matches.Count -eq 1){
                $script:setupHwnd=$matches[0].Hwnd
                return $matches[0].Element
            }
        }catch [Windows.Automation.ElementNotAvailableException]{}
        Start-Sleep -Milliseconds 150
    }while($end.Elapsed.TotalSeconds -lt $seconds)
    Show-OwnedUiaFailure $script:setupProcess $script:setupPath $script:setupHwnd "$id/$name"
    throw "Required same-window owned Setup UIA control $id/$name not observed."
}
function Invoke-Control([string]$id,[string]$name){
    $element=Find-Control $id $name -Enabled
    Assert-Process $script:setupProcess $script:setupPath
    if(![GgeOwnedNativeWindows]::Owns([IntPtr]$script:setupHwnd,[uint32]$script:setupProcess.Id) -or
       ![GgeOwnedNativeWindows]::IsWindowVisible([IntPtr]$script:setupHwnd) -or $element.Current.ProcessId -ne $script:setupProcess.Id){
        throw 'Owned Setup HWND/control authority changed before Invoke.'
    }
    if($element.Current.ControlType -ne [Windows.Automation.ControlType]::Button -or !$element.Current.IsEnabled){throw 'Expected enabled native UIA button.'}
    $element.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
}
function Check-ConfirmationRevision{
    $current=Find-Control 'setup-revision' ''
    $label=$current.Current.Name
    if($label -cnotmatch '^Revision: (initial|[1-9][0-9]?)$'){throw 'Expected bounded canonical visible Setup revision.'}
    if($label -cne 'Revision: initial' -and [int]($label.Substring(10)) -gt 32){throw 'Setup revision exceeds bound.'}
    [void](Find-Control 'setup-confirmation-revision' $label)
}
function Confirm-Action([string]$id,[string]$name){
    Invoke-Control $id $name
    $prompt=switch($id){
        'setup-install' {'Install GGE Manager for the current user only?'}
        'setup-repair' {'Restore missing owned files from the exact bundle?'}
        'setup-update' {'Update only the verified Manager and Setup files?'}
        'setup-uninstall' {'Remove the Manager and its owned shortcut and registration? Presets are untouched. Maintenance Setup remains for reinstall.'}
        default{throw 'Unexpected confirmation action.'}
    }
    [void](Find-Control 'setup-confirmation' $prompt)
    Check-ConfirmationRevision
    Invoke-Control 'setup-confirm' 'Confirm'
}
function Disabled-Update{
    $element=Find-Control 'setup-update' 'Update'
    if($element.Current.ControlType -ne [Windows.Automation.ControlType]::Button -or $element.Current.IsEnabled){throw 'Update must be unavailable for an already installed exact same package.'}
}
function Registration-Check{
    ExactHash $installedManager $managerHash;ExactHash $maintenance $setupHash
    $reg=Get-ItemProperty -LiteralPath $arp
    if($reg.DisplayName -cne 'GGE Manager' -or $reg.DisplayVersion -cne $version -or
       $reg.InstallLocation -ine [IO.Path]::GetDirectoryName($installedManager) -or
       $reg.UninstallString -cne ('"'+$maintenance+'" --uninstall') -or
       $reg.ModifyPath -cne ('"'+$maintenance+'"') -or [string]::IsNullOrWhiteSpace($reg.GgeOwner)){
        throw 'Incorrect exact current-user uninstall metadata.'
    }
    $link=Get-Item -LiteralPath $shortcut
    if($link.PSIsContainer -or ($link.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Shortcut is not an ordinary file.'}
    # Read-only verification of the created Windows Shell Link. Never call Save/Resolve.
    $shell=New-Object -ComObject WScript.Shell
    $lnk=$null
    try{
        $lnk=$shell.CreateShortcut($link.FullName)
        if($lnk.TargetPath -ine $installedManager -or $lnk.Arguments -cne '' -or $lnk.WorkingDirectory -ine [IO.Path]::GetDirectoryName($installedManager)){
            throw 'Incorrect exact owned shortcut target.'
        }
    }finally{if($null -ne $lnk){[void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($lnk)};[void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($shell)}
    SentinelCheck
}
function Removal-Check{
    if((Test-Path -LiteralPath $installedManager) -or (Test-Path -LiteralPath $shortcut) -or (Test-Path -LiteralPath $arp)){throw 'Manager/shortcut/ARP removal not verified.'}
    ExactHash $maintenance $setupHash
    SentinelCheck
}
function Launch-Installed{
    Invoke-Control 'setup-launch' 'Launch Manager'
    $deadline=[Diagnostics.Stopwatch]::StartNew()
    do{
        Budget;Assert-Process $script:setupProcess $script:setupPath
        $matches=@(Get-CimInstance Win32_Process -Filter "ParentProcessId=$($script:setupProcess.Id)" | Where-Object { $_.ExecutablePath -ieq $installedManager })
        if($matches.Count -gt 1){throw 'Ambiguous installed Manager child.'}
        if($matches.Count -eq 1){$script:managerProcess=Get-Process -Id $matches[0].ProcessId;break}
        Start-Sleep -Milliseconds 200
    }while($deadline.Elapsed.TotalSeconds -lt 30)
    if($null -eq $script:managerProcess){throw 'Setup Launch Manager did not create its exact installed child.'}
    do{
        Budget;Assert-Process $script:managerProcess $installedManager
        $roots=@(Get-OwnedUiaRoots $script:managerProcess $installedManager)
        $valid=@()
        foreach($candidate in $roots){
            try{
                $root=$candidate.Root
                $doc=Find-OwnedDocument $root 'manager-main'
                if($null -eq $doc){continue}
                if($null -eq (Exact-Control $doc 'manager-version' $version) -or
                   $null -eq (Exact-Control $doc 'engine-status' 'Движок не подключён') -or
                   $null -eq (Exact-Control $doc 'lab-status' 'Нет соединения со стендом.') -or
                   $null -eq (Exact-Control $doc 'preset-status' 'Нет локальной версии')){continue}
                $install=Exact-Control $doc 'game-install' 'Установить'
                if($null -eq $install -or $install.Current.IsEnabled){continue}
                $valid+= $root
            } catch [Windows.Automation.ElementNotAvailableException] {}
        }
        if($valid.Count -gt 1){throw 'Ambiguous verified installed Manager windows.'}
        if($valid.Count -eq 1){
            ExactHash $installedManager $managerHash
            Stop-Owned $script:managerProcess $installedManager;$script:managerProcess=$null
            Write-Output "PASS actual installed Manager launched by Setup; SHA256 $managerHash, exact native same-window disconnected/version/disabled game install UI."
            return
        }
        Start-Sleep -Milliseconds 200
    }while($deadline.Elapsed.TotalSeconds -lt 45)
    Show-OwnedUiaFailure $script:managerProcess $installedManager 0 'manager-main offline child'
    throw 'Installed Manager native offline view was not observed.'
}
function Uninstall-Verified{
    Registration-Check
    $before=@(SnapshotProfile)
    Start-Setup $maintenance -Uninstall
    # --uninstall selects a confirmation only. Merely launching does not remove a file.
    Registration-Check
    [void](Find-Control 'setup-status' 'Менеджер установлен')
    [void](Find-Control 'setup-confirmation' 'Удалить менеджер и принадлежащие ярлык и запись? Пресеты не затрагиваются. Служебный Setup остаётся для повторной установки.')
    Registration-Check;SameProfile $before
    Invoke-Control 'setup-language-en' 'English'
    [void](Find-Control 'setup-status' 'Manager installed')
    [void](Find-Control 'setup-confirmation' 'Remove the Manager and its owned shortcut and registration? Presets are untouched. Maintenance Setup remains for reinstall.')
    Check-ConfirmationRevision
    Registration-Check;SameProfile $before
    Invoke-Control 'setup-confirm' 'Confirm'
    [void](Find-Control 'setup-result' 'Manager and its owned shortcut and registration removed. The maintenance Setup is retained if present.')
    Removal-Check;SameProfile $before
    Write-Output 'PASS actual UIA Uninstall: exact Manager/ARP/shortcut removed; maintenance and profile/foreign bytes retained.'
}
try{
    if($UninstallOnly){
        Reopen-FixtureSentinels;Uninstall-Verified
        Remove-FixtureSentinels
        return
    }
    foreach($path in @($installedRoot,$shortcut,$arp,$legacyArp,$legacyId,(Join-Path $local 'GGE Manager'),$sentinel)){
        if(Test-Path -LiteralPath $path){throw 'Hosted fixture collision/legacy state; refusing to touch existing data.'}
    }
    Start-FixtureSentinels
    $before=@(SnapshotProfile)
    Start-Setup $setup.FullName
    [void](Find-Control 'setup-status' 'Готов к установке')
    Invoke-Control 'setup-language-en' 'English'
    [void](Find-Control 'setup-status' 'Ready to install')
    [void](Find-Control 'setup-package-sha' "SHA-256: $managerHash")
    [void](Find-Control 'setup-package-version' "Package: $version")
    [void](Find-Control 'setup-install-location' "Location: $installedManager")
    [void](Find-Control 'setup-maintenance-location' "Maintenance Setup: $maintenance")
    Invoke-Control 'setup-language-ru' 'Русский'
    [void](Find-Control 'setup-status' 'Готов к установке')
    Invoke-Control 'setup-language-en' 'English'
    [void](Find-Control 'setup-status' 'Ready to install')
    Invoke-Control 'setup-install' 'Install'
    [void](Find-Control 'setup-confirmation' 'Install GGE Manager for the current user only?')
    Check-ConfirmationRevision
    foreach($path in @($installedRoot,$shortcut,$arp)){if(Test-Path -LiteralPath $path){throw 'Merely requesting Install changed data.'}}
    Invoke-Control 'setup-cancel' 'Cancel'
    [void](Find-Control 'setup-install' 'Install' -Enabled)
    foreach($path in @($installedRoot,$shortcut,$arp)){if(Test-Path -LiteralPath $path){throw 'Cancel changed data.'}}
    SameProfile $before;SentinelCheck
    Confirm-Action 'setup-install' 'Install'
    [void](Find-Control 'setup-result' 'Manager installed and verified.')
    Registration-Check;SameProfile $before;Disabled-Update
    # Explicit fixture-owned exact Manager removal only, to test repair. No broad delete.
    ExactHash $installedManager $managerHash;Remove-Item -LiteralPath $installedManager
    Invoke-Control 'setup-refresh' 'Refresh status'
    [void](Find-Control 'setup-status' 'Repair needed')
    Confirm-Action 'setup-repair' 'Repair'
    [void](Find-Control 'setup-result' 'Manager repaired and verified.')
    Registration-Check;SameProfile $before
    Write-Output "PASS actual UIA Cancel+Install+Repair, RU/EN/RU/EN, exact same-package Update disabled, native registration and shortcut; Setup SHA256 $setupHash; installed Manager SHA256 $managerHash"
    Launch-Installed
    Uninstall-Verified
    if($LeaveInstalledForManagerSmoke){
        $before=@(SnapshotProfile)
        Start-Setup $maintenance
        [void](Find-Control 'setup-status' 'Готов к установке')
        Invoke-Control 'setup-language-en' 'English'
        Confirm-Action 'setup-install' 'Install'
        [void](Find-Control 'setup-result' 'Manager installed and verified.')
        Registration-Check;SameProfile $before
        Write-Output "PASS retained maintenance reinstall. InstalledManager=$installedManager SHA256=$managerHash"
        # Deliberately leave only the verified installation and sentinel for installed Manager
        # smoke/live UIA and a separate -UninstallOnly exact production Setup phase.
    }else{
        Remove-FixtureSentinels
    }
}finally{
    if($null -ne $script:managerProcess){Stop-Owned $script:managerProcess $installedManager}
    if($null -ne $script:setupProcess){Stop-Owned $script:setupProcess $script:setupPath}
    # If verification fails, preserve incomplete journal/payload/registry data for diagnosis.
    # No force-delete of arbitrary or partially owned artifacts; hosted runner is disposable.
}
