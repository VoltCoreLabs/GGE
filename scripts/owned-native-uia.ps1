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
# Shared only by the genuine owned Setup/Manager smoke tests.
function Assert-GgeUiaProcess($process,[string]$path){
    $process.Refresh()
    if($process.HasExited){throw "Owned process exited prematurely ($($process.ExitCode))."}
    if($process.MainModule.FileName -ine $path){throw 'Owned process identity mismatch.'}
}
# Exact already-owned visible top-level window, no inferred candidate.
function Get-OwnedUiaRoots($process,[string]$path,[long]$expectedHwnd=0){
    Assert-GgeUiaProcess $process $path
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
    $condition=[Windows.Automation.AndCondition]::new([Windows.Automation.Condition[]]@(
        [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::AutomationIdProperty,$id),
        [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ControlTypeProperty,[Windows.Automation.ControlType]::Document)
    ))
    foreach($child in $root.FindAll([Windows.Automation.TreeScope]::Descendants,$condition)){$docs+=$child}
    if($docs.Count -gt 1){throw "Ambiguous owned native Document $id"}
    if($docs.Count -eq 1 -and $docs[0].Current.ProcessId -eq $root.Current.ProcessId){return $docs[0]}
    return $null
}
# Diagnostic observations are not acceptance. Only exact owned HWNDs/owned
# nodes, bounded count/depth/time, no screenshots/global input/private paths.
function Show-OwnedUiaFailure($process,[string]$path,[long]$expectedHwnd,[string]$target){
    try{
        Assert-GgeUiaProcess $process $path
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
                    if($id -cin @('setup-root','setup-main','setup-status','setup-install','setup-refresh','manager-main','manager-version','engine-status','lab-status','preset-status','language','lab-title','game-install')){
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

# Only launch-owned, fresh stderr files; never echo raw child output or paths.
function New-GgeUiaStartupLog([string]$parent){
    $base=Get-Item -LiteralPath $parent
    if(!$base.PSIsContainer -or ($base.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Expected ordinary diagnostic temp directory.'}
    $parentPath=[IO.Path]::TrimEndingDirectorySeparator($base.FullName)
    $dir=[IO.Path]::GetFullPath((Join-Path $parentPath ('gge-uia-startup-'+[guid]::NewGuid().ToString('N'))))
    if(Test-Path -LiteralPath $dir){throw 'Diagnostic temp directory collision.'}
    [void][IO.Directory]::CreateDirectory($dir)
    return [pscustomobject]@{Parent=$parentPath;Directory=$dir;Stderr=(Join-Path $dir 'child.stderr.txt')}
}
function Get-GgeUiaStartupDirectory($log){
    $dir=Get-Item -LiteralPath $log.Directory -ErrorAction SilentlyContinue
    if($null -eq $dir){return $null}
    if(!$dir.PSIsContainer -or $dir.FullName -ine $log.Directory -or
       [IO.Path]::TrimEndingDirectorySeparator($dir.Parent.FullName) -ine $log.Parent -or
       ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Diagnostic root changed.'}
    return $dir
}
function Show-GgeUiaStartupLog($log){
    if($null -eq $log){return}
    try{
        $dir=Get-GgeUiaStartupDirectory $log
        if($null -eq $dir){Write-Host 'UIA_DIAG startupStderr=absent';return}
        $file=Get-Item -LiteralPath $log.Stderr -ErrorAction SilentlyContinue
        if($null -eq $file){Write-Host 'UIA_DIAG startupStderr=absent';return}
        if($file.FullName -ine $log.Stderr -or $file.PSIsContainer -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0 -or $file.Length -gt 16384){
            Write-Host 'UIA_DIAG startupStderr=unexpected';return
        }
        $stream=[IO.File]::Open($file.FullName,[IO.FileMode]::Open,[IO.FileAccess]::Read,([IO.FileShare]::ReadWrite))
        try{
            $bytes=[byte[]]::new(16385);$read=0
            while($read -lt $bytes.Length){
                $n=$stream.Read($bytes,$read,$bytes.Length-$read)
                if($n -eq 0){break};$read+=$n
            }
        }finally{$stream.Dispose()}
        if($read -gt 16384){Write-Host 'UIA_DIAG startupStderr=oversized';return}
        $value=[Text.Encoding]::UTF8.GetString($bytes,0,$read)
        $lines=@($value -split '\r?\n' | Where-Object {$_ -cmatch '^GGE_STARTUP role=(setup|manager) stage=[a-z0-9_-]{1,48} result=(ok|error)( code=[a-z0-9_-]{1,48})?$'} | Select-Object -First 24)
        Write-Host "UIA_DIAG startupStderrBytes=$read structuredLines=$($lines.Count)"
        foreach($line in $lines){Write-Host $line}
    }catch{Write-Host "UIA_DIAG startupStderrUnavailable=$($_.Exception.GetType().FullName)"}
}
function Remove-GgeUiaStartupLog($log){
    if($null -eq $log){return}
    # The caller has stopped its exact child before disposing the log.
    $dir=Get-GgeUiaStartupDirectory $log
    if($null -eq $dir){return}
    $items=@(Get-ChildItem -LiteralPath $dir.FullName -Force)
    if($items.Count -gt 1){throw 'Unexpected diagnostic files; refusing cleanup.'}
    if($items.Count -eq 1){
        $item=$items[0]
        if($item.FullName -ine $log.Stderr -or $item.PSIsContainer -or
           ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Unexpected diagnostic file; refusing cleanup.'}
        Remove-Item -LiteralPath $item.FullName
    }
    [IO.Directory]::Delete($dir.FullName,$false)
}
