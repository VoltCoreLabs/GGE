# Isolated hosted read-only provider observation, NOT the mandatory importer
# acceptance gate. Never sets a path/value, invokes a modal control, imports,
# saves or connects. Only exact transient Manager UI steps open its real modal.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$ManagerExe)
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
if(!$IsWindows -or $env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or
   $env:GITHUB_REF -cne 'refs/heads/gge-diagnostic/owned-lab-modal'){throw 'Isolated hosted modal diagnostic branch only.'}
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
. (Join-Path $PSScriptRoot '../../../scripts/owned-native-uia.ps1')
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class GgeModalIdentity {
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
    const uint QueryFlags=0x23; // SMTO_BLOCK|SMTO_ABORTIFHUNG|SMTO_ERRORONEXIT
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
}
'@
$root=(Get-Item -LiteralPath (Join-Path $PSScriptRoot '../../..')).FullName
$target=(Get-Item -LiteralPath (Join-Path $root 'target')).FullName
$release=(Get-Item -LiteralPath (Join-Path (Join-Path $target 'x86_64-pc-windows-msvc') 'release')).FullName
$manager=Get-Item -LiteralPath $ManagerExe
if($manager.FullName -ine (Join-Path $release 'gge-manager.exe') -or $manager.PSIsContainer -or $manager.Length -le 0 -or ($manager.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Expected actual exact native Manager artifact.'}
$managerHash=(Get-FileHash -LiteralPath $manager.FullName -Algorithm SHA256).Hash
$profile=Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'io.voltcorelabs.gge.manager'
if(Test-Path -LiteralPath $profile){throw 'Hosted diagnostic requires absent fixed profile root; no store adoption.'}
$script:process=$null;$script:mainHwnd=0L;$script:modalHwnd=0L;$script:english=$false;$startupLog=$null
$desc=[Windows.Automation.TreeScope]::Descendants
$expectedButton='Select standalone lab JSON'
function Find-Id($doc,[string]$id){
    $condition=[Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::AutomationIdProperty,$id)
    $all=$doc.FindAll($desc,$condition)
    if($all.Count -gt 1){throw 'Ambiguous exact Manager control.'}
    if($all.Count -eq 1){return $all[0]};return $null
}
function Read-Main {
    Assert-GgeUiaProcess $script:process $manager.FullName
    if($script:mainHwnd -eq 0){
        $docs=@(foreach($window in (Get-OwnedUiaRoots $script:process $manager.FullName)){
            $doc=Find-OwnedDocument $window.Root 'manager-main'
            if($null -ne $doc){[pscustomobject]@{Doc=$doc;Hwnd=$window.Hwnd}}
        })
    }else{
        $native=[IntPtr]$script:mainHwnd
        if(![GgeOwnedNativeWindows]::Owns($native,[uint32]$script:process.Id) -or ![GgeOwnedNativeWindows]::IsWindowVisible($native)){return $null}
        $element=[Windows.Automation.AutomationElement]::FromHandle($native)
        if($null -eq $element -or $element.Current.ProcessId -ne $script:process.Id -or [long]$element.Current.NativeWindowHandle -ne $script:mainHwnd){return $null}
        $doc=Find-OwnedDocument $element 'manager-main';if($null -eq $doc){return $null}
        $docs=@([pscustomobject]@{Doc=$doc;Hwnd=$script:mainHwnd})
    }
    if($docs.Count -gt 1){throw 'Ambiguous owned Manager workspace.'};if($docs.Count -ne 1){return $null}
    $doc=$docs[0].Doc;$off=Find-Id $doc 'engine-status';$lab=Find-Id $doc 'lab-status';$install=Find-Id $doc 'game-install'
    $engine=if($script:english){'Engine disconnected'}else{'Движок не подключён'}
    $peer=if($script:english){'No lab connection.'}else{'Нет соединения со стендом.'}
    if($null -eq $off -or $null -eq $lab -or $null -eq $install -or $off.Current.Name -cne $engine -or $lab.Current.Name -cne $peer){return $null}
    if($install.Current.IsEnabled -or $null -ne (Find-Id $doc 'lab-session') -or $null -ne (Find-Id $doc 'lab-ack')){throw 'Unexpected live/game authority.'}
    if($script:mainHwnd -eq 0){$script:mainHwnd=$docs[0].Hwnd}
    Assert-GgeUiaProcess $script:process $manager.FullName
    if(![GgeOwnedNativeWindows]::Owns([IntPtr]$script:mainHwnd,[uint32]$script:process.Id) -or ![GgeOwnedNativeWindows]::IsWindowVisible([IntPtr]$script:mainHwnd) -or $doc.Current.ProcessId -ne $script:process.Id){return $null}
    return $doc
}
function Wait-Observed([scriptblock]$predicate,[string]$description){
    $timer=[Diagnostics.Stopwatch]::StartNew()
    do{try{$value=& $predicate;if($null -ne $value){return $value}}catch [Windows.Automation.ElementNotAvailableException]{};Start-Sleep -Milliseconds 100}while($timer.Elapsed.TotalSeconds -lt 30)
    throw "Exact diagnostic observation unavailable: $description"
}
function Invoke-MainButton([string]$id,[string]$expectedName){
    $item=Wait-Observed {
        $doc=Read-Main;if($null -eq $doc){return}
        $control=Find-Id $doc $id
        if($null -ne $control -and $control.Current.ProcessId -eq $script:process.Id -and $control.Current.ControlType -eq [Windows.Automation.ControlType]::Button -and $control.Current.Name -ceq $expectedName -and $control.Current.IsEnabled){return $control}
    } 'fixed Manager button'
    Assert-GgeUiaProcess $script:process $manager.FullName
    if(![GgeOwnedNativeWindows]::Owns([IntPtr]$script:mainHwnd,[uint32]$script:process.Id) -or ![GgeOwnedNativeWindows]::IsWindowVisible([IntPtr]$script:mainHwnd) -or $item.Current.ProcessId -ne $script:process.Id -or !$item.Current.IsEnabled -or $item.Current.Name -cne $expectedName -or $item.Current.ControlType -ne [Windows.Automation.ControlType]::Button){throw 'Exact Manager button changed.'}
    $item.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
}
function Assert-Modal {
    Assert-GgeUiaProcess $script:process $manager.FullName
    if(![GgeModalIdentity]::Modal([IntPtr]$script:modalHwnd,[IntPtr]$script:mainHwnd,[uint32]$script:process.Id)){throw 'Retained exact modal changed.'}
}
function ModalRoot {
    $observation=[GgeModalIdentity]::Observe([uint32]$script:process.Id,[IntPtr]$script:mainHwnd)
    if(!$observation.Complete -or $observation.Dialogs.Count -gt 1){throw 'Ambiguous or incomplete same-owner modal.'}
    if($observation.Dialogs.Count -ne 1){return $null}
    $observedHwnd=$observation.Dialogs[0].ToInt64()
    if($script:modalHwnd -ne 0 -and $script:modalHwnd -ne $observedHwnd){throw 'Retained exact modal replaced.'}
    $script:modalHwnd=$observedHwnd;Assert-Modal
    $element=[Windows.Automation.AutomationElement]::FromHandle([IntPtr]$script:modalHwnd)
    if($null -eq $element -or $element.Current.ProcessId -ne $script:process.Id -or [long]$element.Current.NativeWindowHandle -ne $script:modalHwnd){return $null}
    Assert-Modal
    Write-Host "MODAL_IDENTITY rootExact=True samePid=$($observation.SamePid) visible=$($observation.Visible) direct=$($observation.Direct)"
    return $element
}
function LabelClass([AllowNull()][string]$value){
    if([string]::IsNullOrEmpty($value)){return 'empty'}
    if($value -ceq $expectedButton){return 'expected-affirmative'}
    if($value -cin @('File name:','File name')){return 'expected-filename'}
    if($value -ceq 'Open'){return 'default-open'};if($value -ceq 'Save'){return 'default-save'};if($value -ceq 'Cancel'){return 'cancel'}
    return 'other-omitted'
}
function NumericId([AllowNull()][string]$value){
    if([string]::IsNullOrEmpty($value)){return 'empty'}
    if($value -cmatch '^[0-9]{1,5}$'){return $value};return 'other-omitted'
}
function Same-ModalTree($element,$modalRoot){
    if($null -eq $element){return $false}
    $node=$element;$walker=[Windows.Automation.TreeWalker]::RawViewWalker
    for($depth=0;$depth -lt 17 -and $null -ne $node;$depth++){
        Assert-Modal
        if($node.Current.ProcessId -ne $script:process.Id){return $false}
        if([Windows.Automation.Automation]::Compare($node,$modalRoot)){return $true}
        $node=$walker.GetParent($node)
    };return $false
}
function NativeChild($element){
    Assert-Modal
    return [GgeModalIdentity]::Child([IntPtr]([long]$element.Current.NativeWindowHandle),[IntPtr]$script:modalHwnd,[IntPtr]$script:mainHwnd,[uint32]$script:process.Id)
}
function NativeCaption($element,[string]$kind){
    Assert-Modal
    return [GgeModalIdentity]::Caption([IntPtr]([long]$element.Current.NativeWindowHandle),[IntPtr]$script:modalHwnd,[IntPtr]$script:mainHwnd,[uint32]$script:process.Id,$kind)
}
function Label-Relation($control,$modalRoot){
    # The actual UIA LabeledBy relation is authoritative only within the
    # same retained modal; follow at most one Edit or ComboBox association.
    $labeler=$control.Current.LabeledBy
    if($null -eq $labeler -or !(Same-ModalTree $labeler $modalRoot) -or $labeler.Current.ControlType -ne [Windows.Automation.ControlType]::Text){return 'none'}
    $nameClass=LabelClass ([string]$labeler.Current.Name)
    $metadata=NativeChild $labeler
    $captionClass='unavailable';if($metadata.Exact -and $metadata.Class -ceq 'static'){$captionClass=LabelClass (NativeCaption $labeler 'static')}
    Write-Host "MODAL_LABEL relation=True role=text name=$nameClass nativeExact=$($metadata.Exact) nativeId=$($metadata.Id) nativeClass=$($metadata.Class) caption=$captionClass"
    if($nameClass -ceq 'expected-filename' -or $captionClass -ceq 'expected-filename'){return 'expected-filename'}
    return 'unverified'
}
function Legacy-Observation($element){
    # The unmanaged pattern is documented; a managed wrapper is not present
    # in all UIAutomationClient assemblies. Never assume that type exists.
    $legacyType=[Windows.Automation.AutomationElement].Assembly.GetType('System.Windows.Automation.LegacyIAccessiblePattern',$false)
    if($null -ne $legacyType){
        $field=$legacyType.GetField('Pattern',[Reflection.BindingFlags]::Public -bor [Reflection.BindingFlags]::Static)
        $pattern=$null
        if($null -ne $field -and $element.TryGetCurrentPattern($field.GetValue($null),[ref]$pattern)){
            return [pscustomobject]@{ManagedWrapper=$true;Available=$true;Role=$pattern.Current.Role;Default=(($pattern.Current.State -band 0x100)-ne 0);NameClass=(LabelClass ([string]$pattern.Current.Name))}
        }
    }
    return [pscustomobject]@{ManagedWrapper=($null -ne $legacyType);Available=$false;Role=0;Default=$false;NameClass='unavailable'}
}
function Observe-View($modalRoot,$walker,[string]$view){
    Assert-Modal
    $stack=[Collections.Generic.Stack[object]]::new();$first=$walker.GetFirstChild($modalRoot);if($null -ne $first){$stack.Push([pscustomobject]@{Node=$first;Depth=1;Combo=$null})}
    $clock=[Diagnostics.Stopwatch]::StartNew();$visited=0;$pruned=0;$foreign=0;$buttons=0;$edits=0;$positiveEdits=0;$captionButtons=0;$complete=$true
    $filenameCandidates=[Collections.Generic.List[object]]::new();$captionCandidates=[Collections.Generic.List[object]]::new()
    while($stack.Count -gt 0){
        Assert-Modal
        if($visited -ge 256 -or $clock.ElapsedMilliseconds -ge 3000){$complete=$false;break}
        $entry=$stack.Pop();$node=$entry.Node;$visited++
        $next=$walker.GetNextSibling($node);if($null -ne $next){$stack.Push([pscustomobject]@{Node=$next;Depth=$entry.Depth;Combo=$entry.Combo})}
        if($node.Current.ProcessId -ne $script:process.Id){$foreign++;$complete=$false;continue}
        $role=$node.Current.ControlType;$combo=$entry.Combo
        if($role -eq [Windows.Automation.ControlType]::Button -or $role -eq [Windows.Automation.ControlType]::Edit){
            $metadata=NativeChild $node;$nameClass=LabelClass ([string]$node.Current.Name);$automationId=NumericId ([string]$node.Current.AutomationId);$legacy=Legacy-Observation $node
            if($role -eq [Windows.Automation.ControlType]::Button){
                $buttons++;$pattern=$null;$invoke=$node.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern,[ref]$pattern)
                $caption='unavailable';if($metadata.Exact -and $metadata.Class -ceq 'button'){$caption=LabelClass (NativeCaption $node 'button')}
                $positive=$caption -ceq 'expected-affirmative' -and $metadata.Exact -and $metadata.Visible -and $metadata.Enabled -and $invoke -and $node.Current.IsEnabled -and (Same-ModalTree $node $modalRoot)
                if($positive){$captionButtons++;$captionCandidates.Add($node)}
                Write-Host "MODAL_CONTROL view=$view role=button index=$buttons name=$nameClass automationId=$automationId nativePresent=$($metadata.Present) nativeExact=$($metadata.Exact) nativeDirect=$($metadata.Direct) nativeId=$($metadata.Id) class=$($metadata.Class) parentId=$($metadata.ParentId) parentClass=$($metadata.ParentClass) visible=$($metadata.Visible) enabled=$($node.Current.IsEnabled) invoke=$invoke nativeCaption=$caption managedLegacyWrapper=$($legacy.ManagedWrapper) legacy=$($legacy.Available) legacyRole=$($legacy.Role) legacyDefault=$($legacy.Default) legacyName=$($legacy.NameClass) positiveCaption=$positive"
            }else{
                $edits++;$pattern=$null;$valuePattern=$node.TryGetCurrentPattern([Windows.Automation.ValuePattern]::Pattern,[ref]$pattern);$writable=$valuePattern -and !$pattern.Current.IsReadOnly
                $relation=Label-Relation $node $modalRoot;$comboRelation='none'
                if($null -ne $combo -and (Same-ModalTree $combo $modalRoot)){$comboRelation=Label-Relation $combo $modalRoot}
                $filename=$nameClass -ceq 'expected-filename' -or $relation -ceq 'expected-filename' -or $comboRelation -ceq 'expected-filename' -or ($legacy.Available -and $legacy.Role -eq 42 -and $legacy.NameClass -ceq 'expected-filename')
                $positive=$filename -and $valuePattern -and $writable -and $node.Current.IsEnabled -and (Same-ModalTree $node $modalRoot)
                if($positive){$positiveEdits++;$filenameCandidates.Add($node)}
                # Never read ValuePattern.Current.Value, Text or an arbitrary label.
                Write-Host "MODAL_CONTROL view=$view role=edit index=$edits name=$nameClass automationId=$automationId nativePresent=$($metadata.Present) nativeExact=$($metadata.Exact) nativeId=$($metadata.Id) class=$($metadata.Class) parentId=$($metadata.ParentId) parentClass=$($metadata.ParentClass) enabled=$($node.Current.IsEnabled) valuePattern=$valuePattern writable=$writable labelRelation=$relation comboLabelRelation=$comboRelation managedLegacyWrapper=$($legacy.ManagedWrapper) legacy=$($legacy.Available) legacyRole=$($legacy.Role) legacyName=$($legacy.NameClass) positiveFilename=$positive"
            }
        }elseif($role -eq [Windows.Automation.ControlType]::ComboBox){$combo=$node}
        if($role -in @([Windows.Automation.ControlType]::List,[Windows.Automation.ControlType]::ListItem,[Windows.Automation.ControlType]::DataGrid,[Windows.Automation.ControlType]::DataItem,[Windows.Automation.ControlType]::Tree,[Windows.Automation.ControlType]::TreeItem)){$pruned++;continue}
        $child=$walker.GetFirstChild($node)
        if($null -ne $child){if($entry.Depth -ge 16){$complete=$false}else{$stack.Push([pscustomobject]@{Node=$child;Depth=($entry.Depth+1);Combo=$combo})}}
    }
    Assert-Modal
    if($clock.ElapsedMilliseconds -ge 3000){$complete=$false}
    Write-Host "MODAL_VIEW view=$view boundedScanComplete=$complete visited=$visited contentPruned=$pruned foreignPruned=$foreign buttons=$buttons edits=$edits captionButtons=$captionButtons positiveFilenameEdits=$positiveEdits"
    return [pscustomobject]@{Complete=$complete;CaptionButtons=$captionButtons;PositiveEdits=$positiveEdits;CaptionCandidates=$captionCandidates.ToArray();FilenameCandidates=$filenameCandidates.ToArray()}
}
function Observe-Default($modalRoot){
    Assert-Modal
    $actual=[GgeModalIdentity]::Default([IntPtr]$script:modalHwnd,[IntPtr]$script:mainHwnd,[uint32]$script:process.Id)
    $metadata=[GgeModalIdentity]::Child($actual.IdOkHwnd,[IntPtr]$script:modalHwnd,[IntPtr]$script:mainHwnd,[uint32]$script:process.Id)
    $caption='unavailable';$providerExact=$false;$invoke=$false;$enabled=$false;$name='unavailable'
    if($metadata.Exact -and $metadata.Class -ceq 'button' -and $metadata.Id -eq 1 -and $metadata.Visible -and $metadata.Enabled){
        $caption=LabelClass ([GgeModalIdentity]::Caption($actual.IdOkHwnd,[IntPtr]$script:modalHwnd,[IntPtr]$script:mainHwnd,[uint32]$script:process.Id,'button'))
        $element=[Windows.Automation.AutomationElement]::FromHandle($actual.IdOkHwnd)
        if($null -ne $element -and $element.Current.ProcessId -eq $script:process.Id -and [long]$element.Current.NativeWindowHandle -eq $actual.IdOkHwnd.ToInt64() -and $element.Current.ControlType -eq [Windows.Automation.ControlType]::Button -and (Same-ModalTree $element $modalRoot)){
            $providerExact=$true;$name=LabelClass ([string]$element.Current.Name);$pattern=$null;$invoke=$element.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern,[ref]$pattern);$enabled=$element.Current.IsEnabled
        }
    }
    Assert-Modal
    $post=[GgeModalIdentity]::Child($actual.IdOkHwnd,[IntPtr]$script:modalHwnd,[IntPtr]$script:mainHwnd,[uint32]$script:process.Id)
    $positive=$actual.QueryOk -and $actual.HasDefault -and $actual.Id -eq 1 -and $metadata.Exact -and $metadata.Id -eq 1 -and $caption -ceq 'expected-affirmative' -and $providerExact -and $invoke -and $enabled -and $post.Exact -and $post.Id -eq 1 -and $post.Class -ceq 'button' -and $post.Visible -and $post.Enabled
    Write-Host "MODAL_DEFAULT query=$($actual.QueryOk) hasDefault=$($actual.HasDefault) defaultId=$($actual.Id) idokExact=$($metadata.Exact) idokDirect=$($metadata.Direct) idokId=$($metadata.Id) class=$($metadata.Class) visible=$($metadata.Visible) enabled=$($metadata.Enabled) caption=$caption providerExact=$providerExact name=$name invoke=$invoke providerEnabled=$enabled positive=$positive"
    return $positive
}
try{
    $startupLog=New-GgeUiaStartupLog $target
    $script:process=Start-Process -FilePath $manager.FullName -PassThru -WindowStyle Normal -RedirectStandardError $startupLog.Stderr
    Assert-GgeUiaProcess $script:process $manager.FullName
    [void](Wait-Observed {Read-Main} 'initial offline Manager')
    Invoke-MainButton 'language' 'Switch to English';$script:english=$true
    [void](Wait-Observed {Read-Main} 'English offline Manager')
    Invoke-MainButton 'advanced-toggle' 'Advanced diagnostics'
    Invoke-MainButton 'imported-lab-open' 'Open standalone lab report'
    $modalRoot=Wait-Observed {ModalRoot} 'exact native modal root'
    $defaultPositive=Observe-Default $modalRoot
    $controlView=Observe-View $modalRoot ([Windows.Automation.TreeWalker]::ControlViewWalker) 'control'
    $rawView=Observe-View $modalRoot ([Windows.Automation.TreeWalker]::RawViewWalker) 'raw'
    # A default button alone or a unique unnamed edit is never evidence.
    # The two views must independently yield one semantic filename relation;
    # an exact native custom caption or the stricter IDOK/default/handle proof
    # is positive affirmative identity observation only. No action follows.
    $sameCaption=$controlView.Complete -and $rawView.Complete -and $controlView.CaptionButtons -eq 1 -and $rawView.CaptionButtons -eq 1 -and [Windows.Automation.Automation]::Compare($controlView.CaptionCandidates[0],$rawView.CaptionCandidates[0])
    $buttonPositive=$defaultPositive -or $sameCaption
    $filenamePositive=$controlView.Complete -and $rawView.Complete -and $controlView.PositiveEdits -eq 1 -and $rawView.PositiveEdits -eq 1 -and [Windows.Automation.Automation]::Compare($controlView.FilenameCandidates[0],$rawView.FilenameCandidates[0])
    Write-Host "MODAL_IDENTITY affirmativePositive=$buttonPositive filenamePositive=$filenamePositive diagnosticOnly=True"
    if(!$buttonPositive -or !$filenamePositive){throw 'Positive exact modal semantic identities not observed; no action taken.'}
    Write-Output 'PASS positive actual owned modal identity observation ONLY; no import, save or interaction with modal controls.'
} finally {
    if($null -ne $script:process){Stop-GgeUiaProcess $script:process $manager.FullName}
    if($null -ne $startupLog){Show-GgeUiaStartupLog $startupLog;Remove-GgeUiaStartupLog $startupLog}
    if(Test-Path -LiteralPath $profile){throw 'Read-only modal diagnostic unexpectedly created profile data; preserve.'}
    if((Get-FileHash -LiteralPath $manager.FullName -Algorithm SHA256).Hash -cne $managerHash){throw 'Manager artifact changed; preserve.'}
}
