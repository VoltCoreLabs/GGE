# Explicit hosted Windows native UIA witness; no global input or game/runtime
# connection. One actual standalone WARP recorder, same owned Manager and its
# positively qualified native Open dialogs and accessible Documents export.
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
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class GgeOwnedLabDialog {
    private delegate bool EnumProc(IntPtr hwnd, IntPtr param);
    [DllImport("user32.dll", ExactSpelling=true, SetLastError=true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool EnumWindows(EnumProc callback, IntPtr param);
    [DllImport("user32.dll", ExactSpelling=true)] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll", ExactSpelling=true)]
    [return: MarshalAs(UnmanagedType.Bool)] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll", ExactSpelling=true)] static extern IntPtr GetWindow(IntPtr hwnd, uint command);
    [DllImport("user32.dll", CharSet=CharSet.Unicode, ExactSpelling=true)] static extern int GetClassNameW(IntPtr hwnd, StringBuilder name, int maximum);
    static bool Owns(IntPtr hwnd, uint pid) {
        uint actual;
        return hwnd != IntPtr.Zero && GetWindowThreadProcessId(hwnd, out actual) != 0 && pid != 0 && actual == pid;
    }
    static bool IsDialogClass(IntPtr hwnd, out bool observed) {
        var name = new StringBuilder(32);
        int length = GetClassNameW(hwnd, name, name.Capacity);
        observed = length > 0;
        return length == 6 && String.Equals(name.ToString(), "#32770", StringComparison.Ordinal);
    }
    public static bool IsOwnedFileDialog(IntPtr dialog, IntPtr owner) {
        if(dialog == IntPtr.Zero || owner == IntPtr.Zero || dialog == owner || GetWindow(dialog, 4) != owner) return false; // GW_OWNER
        bool observed;
        return IsDialogClass(dialog, out observed);
    }
    public sealed class Observation {
        public int SamePid { get; internal set; }
        public int Visible { get; internal set; }
        public int DialogClass { get; internal set; }
        public int DirectOwner { get; internal set; }
        public bool OwnerValid { get; internal set; }
        public bool Complete { get; internal set; }
        public IntPtr[] Dialogs { get; internal set; }
    }
    // A separate modal-specific enumeration, never the shared all-HWND Exact.
    // Count only our retained process's windows and bound both total and
    // visible counts. Hidden helpers are counted for the bound/diagnostic,
    // never queried for class or used as UIA candidates. No other PID's
    // class, name, owner or provider is inspected.
    public static Observation Observe(uint pid, IntPtr owner) {
        var result = new Observation();
        var dialogs = new List<IntPtr>();
        result.OwnerValid = Owns(owner, pid) && IsWindowVisible(owner);
        bool validOwnerAtStart = result.OwnerValid;
        EnumProc callback = (hwnd, param) => {
            if (!Owns(hwnd, pid)) return true;
            if (++result.SamePid > 128) return false;
            if (!IsWindowVisible(hwnd)) return true;
            if (++result.Visible > 16) return false;
            if (!Owns(hwnd, pid) || !IsWindowVisible(hwnd)) return false;
            bool observed;
            bool isDialog = IsDialogClass(hwnd, out observed);
            if (!observed || !Owns(hwnd, pid) || !IsWindowVisible(hwnd)) return false;
            if (!isDialog) return true;
            ++result.DialogClass;
            if (validOwnerAtStart && hwnd != owner && GetWindow(hwnd, 4) == owner) {
                ++result.DirectOwner;
                dialogs.Add(hwnd);
            }
            return true;
        };
        result.Complete = EnumWindows(callback, IntPtr.Zero);
        result.OwnerValid = validOwnerAtStart && Owns(owner, pid) && IsWindowVisible(owner);
        result.Dialogs = dialogs.ToArray();
        return result;
    }
}
// Native control identity code from the actual successful read-only v3 witness.
public static class GgeOwnedLabModalControls {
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
    [StructLayout(LayoutKind.Sequential)] struct Rect { public int Left,Top,Right,Bottom; }
    [StructLayout(LayoutKind.Sequential)] struct ComboInfo {
        public uint Size; public Rect ItemRect,ButtonRect; public uint ButtonState;
        public IntPtr Combo,Item,List;
    }
    [DllImport("user32.dll", ExactSpelling=true)] [return: MarshalAs(UnmanagedType.Bool)] static extern bool GetComboBoxInfo(IntPtr combo,ref ComboInfo info);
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
    public sealed class ComboObservation {
        public IntPtr Inner {get;internal set;} public IntPtr Outer {get;internal set;}
        public bool InnerExact {get;internal set;} public bool InnerVisible {get;internal set;} public bool InnerEnabled {get;internal set;} public bool DirectEditParent {get;internal set;}
        public int InnerId {get;internal set;} public int OuterId {get;internal set;} public string OuterClass {get;internal set;}
        public bool InfoQuery {get;internal set;} public bool InfoComboPresent {get;internal set;} public bool InfoItemPresent {get;internal set;}
        public bool InfoComboExact {get;internal set;} public bool InfoItemExact {get;internal set;} public bool InfoPositive {get;internal set;}
        public bool OuterExact {get;internal set;} public bool OuterVisible {get;internal set;} public bool OuterEnabled {get;internal set;} public bool DirectInnerParent {get;internal set;}
        public bool OuterComboQuery {get;internal set;} public bool OuterEditQuery {get;internal set;} public bool OuterComboExact {get;internal set;} public bool OuterEditExact {get;internal set;} public bool OuterPositive {get;internal set;}
    }
    static ComboObservation ObserveCombo(IntPtr combo,IntPtr edit,IntPtr modal,IntPtr owner,uint pid) {
        var r=new ComboObservation{Inner=combo,InnerId=-1,OuterId=-1,OuterClass="unavailable"};
        var inner=Child(combo,modal,owner,pid);
        r.InnerId=inner.Id;r.InnerExact=inner.Exact&&inner.Class=="combo"&&Depth(combo,modal,owner,pid);
        r.InnerVisible=inner.Visible;r.InnerEnabled=inner.Enabled;
        r.DirectEditParent=r.InnerExact&&Depth(edit,modal,owner,pid)&&GetParent(edit)==combo;
        if(!r.DirectEditParent)return r;
        // Split every native predicate so a refusal has an observed cause.
        // GetComboBoxInfo's actual hwndItem is not a guessed dialog ID.
        var info=new ComboInfo{Size=(uint)Marshal.SizeOf<ComboInfo>()};
        r.InfoQuery=GetComboBoxInfo(combo,ref info);
        r.InfoComboPresent=r.InfoQuery&&info.Combo!=IntPtr.Zero;r.InfoItemPresent=r.InfoQuery&&info.Item!=IntPtr.Zero;
        r.InfoComboExact=r.InfoQuery&&info.Combo==combo;r.InfoItemExact=r.InfoQuery&&info.Item==edit;
        r.InfoPositive=r.InfoComboExact&&r.InfoItemExact&&ActiveChild(edit,modal,owner,pid,"edit")&&GetParent(edit)==combo&&ActiveChild(combo,modal,owner,pid,"combo");

        var outer=GetParent(combo);r.Outer=outer;
        if(outer==modal){r.OuterClass="dialog";return r;}
        var outside=Child(outer,modal,owner,pid);r.OuterId=outside.Id;r.OuterClass=outside.Class;
        r.OuterExact=outside.Exact&&outside.Class=="comboex"&&Depth(outer,modal,owner,pid);
        r.OuterVisible=outside.Visible;r.OuterEnabled=outside.Enabled;
        r.DirectInnerParent=r.OuterExact&&GetParent(combo)==outer;
        if(!r.DirectInnerParent||!r.OuterVisible||!r.OuterEnabled)return r;
        // Modern ComboBoxEx exposes its actual child combo AND edit through
        // these documented read-only HWND-returning messages. They carry
        // zero parameters, no remote pointer buffer, no text or value.
        // https://learn.microsoft.com/en-us/windows/win32/controls/cbem-getcombocontrol
        // https://learn.microsoft.com/en-us/windows/win32/controls/cbem-geteditcontrol
        UIntPtr comboResult,editResult;
        r.OuterComboQuery=QueryMessage(outer,0x406,UIntPtr.Zero,IntPtr.Zero,QueryFlags,500,out comboResult)!=IntPtr.Zero;
        r.OuterComboExact=r.OuterComboQuery&&comboResult.ToUInt64()==unchecked((ulong)combo.ToInt64());
        if(!ActiveChild(outer,modal,owner,pid,"comboex")||GetParent(combo)!=outer||GetParent(edit)!=combo)return r;
        r.OuterEditQuery=QueryMessage(outer,0x407,UIntPtr.Zero,IntPtr.Zero,QueryFlags,500,out editResult)!=IntPtr.Zero;
        r.OuterEditExact=r.OuterEditQuery&&editResult.ToUInt64()==unchecked((ulong)edit.ToInt64());
        r.OuterPositive=r.OuterComboExact&&r.OuterEditExact&&ActiveChild(outer,modal,owner,pid,"comboex")&&
            ActiveChild(combo,modal,owner,pid,"combo")&&ActiveChild(edit,modal,owner,pid,"edit")&&
            GetParent(combo)==outer&&GetParent(edit)==combo;
        return r;
    }
    static bool FilenameCaption(string caption) {
        switch(caption) {
            case "File name:": case "File name": case "Filename:": case "Filename":
            case "File &name:": case "File &name": case "&File name:": case "&File name": return true;
            default:return false;
        }
    }
    public sealed class NativeEditObservation {
        public IntPtr Edit {get;internal set;} public IntPtr TabTarget {get;internal set;} public IntPtr Label {get;internal set;} public IntPtr ForwardTarget {get;internal set;}
        public ComboObservation Relation {get;internal set;}
        public int EditId {get;internal set;} public int ParentId {get;internal set;} public int TargetId {get;internal set;} public int LabelId {get;internal set;}
        public string ParentClass {get;internal set;} public string TargetClass {get;internal set;}
        public bool Active {get;internal set;} public bool WritableOrdinary {get;internal set;} public bool ComboRelation {get;internal set;} public bool OuterRelation {get;internal set;}
        public bool TabStopExact {get;internal set;} public bool StaticLabelExact {get;internal set;} public bool ExpectedFilenameCaption {get;internal set;} public bool ForwardTabExact {get;internal set;} public bool Positive {get;internal set;}
        public bool TargetHasTabStop {get;internal set;} public bool ForwardToTarget {get;internal set;} public bool ForwardToInner {get;internal set;} public bool ForwardToEdit {get;internal set;} public string LabelSearch {get;internal set;}
    }
    static NativeEditObservation ObserveEdit(IntPtr edit,IntPtr modal,IntPtr owner,uint pid) {
        var r=new NativeEditObservation{Edit=edit,EditId=-1,ParentId=-1,TargetId=-1,LabelId=-1,ParentClass="unavailable",TargetClass="unavailable",LabelSearch="not-admitted",
            Relation=new ComboObservation{InnerId=-1,OuterId=-1,OuterClass="unavailable"}};
        var meta=Child(edit,modal,owner,pid);r.EditId=meta.Id;r.ParentId=meta.ParentId;r.ParentClass=meta.ParentClass;
        r.Active=ActiveChild(edit,modal,owner,pid,"edit");
        uint editStyle;
        r.WritableOrdinary=r.Active&&Style(edit,out editStyle)&&(editStyle&(EditReadOnly|EditPassword|EditMultiline))==0;
        if(!r.WritableOrdinary)return r;
        var parent=GetParent(edit);var target=edit;
        if(parent!=modal&&Kind(parent)=="combo") {
            r.Relation=ObserveCombo(parent,edit,modal,owner,pid);
            r.ComboRelation=r.Relation.InfoPositive;r.OuterRelation=r.Relation.OuterPositive;
            // An actual ComboBoxEx must affirm BOTH exact native children.
            // No historic ID, ordinal, or sole-edit inference is accepted.
            if(r.Relation.OuterClass=="comboex"){
                if(!r.OuterRelation){r.LabelSearch="outer-relation-unproved";return r;}
                target=r.Relation.Outer;
            }else{
                if(!r.ComboRelation){r.LabelSearch="combo-relation-unproved";return r;}
                target=parent;
            }
        }else if(parent!=modal&&Kind(parent)=="comboex"){r.LabelSearch="direct-outer-edit-unproved";return r;}
        r.TabTarget=target;var targetMeta=Child(target,modal,owner,pid);
        r.TargetId=targetMeta.Id;r.TargetClass=targetMeta.Class;
        uint targetStyle;
        r.TargetHasTabStop=Style(target,out targetStyle)&&(targetStyle&TabStop)!=0;
        if(!targetMeta.Exact||!targetMeta.Visible||!targetMeta.Enabled){r.LabelSearch="target-inactive";return r;}
        var labelParent=GetParent(target);
        if(labelParent!=modal&&!Depth(labelParent,modal,owner,pid)){r.LabelSearch="parent-unproved";return r;}
        var sibling=target;var seen=new HashSet<IntPtr>{target};
        for(int i=0;i<128;++i){
            sibling=GetWindow(sibling,3); // GW_HWNDPREV, documented reverse label lookup
            if(sibling==IntPtr.Zero||!seen.Add(sibling)||!Depth(sibling,modal,owner,pid)||GetParent(sibling)!=labelParent){r.LabelSearch="sibling-end-or-changed";return r;}
            if(Kind(sibling)=="static"){
                r.LabelSearch="static";r.Label=sibling;var labelMeta=Child(sibling,modal,owner,pid);r.LabelId=labelMeta.Id;
                r.StaticLabelExact=labelMeta.Exact&&labelMeta.Visible&&GetParent(sibling)==labelParent;
                r.ExpectedFilenameCaption=r.StaticLabelExact&&FilenameCaption(Caption(sibling,modal,owner,pid,"static"));
                if(!r.ExpectedFilenameCaption)return r;
                // The known Static must lead to the actual verified control.
                // GetNextDlgTabItem can descend WS_EX_CONTROLPARENT; allow an
                // exact inner Combo/Edit only when the above HWND-returning
                // native relation proved it, never a generic tab ordinal.
                var next=GetNextDlgTabItem(labelParent,sibling,false);r.ForwardTarget=next;
                r.ForwardToTarget=next==target;
                r.ForwardToInner=r.OuterRelation&&next==parent;
                r.ForwardToEdit=r.OuterRelation&&next==edit;
                uint nextStyle;
                r.TabStopExact=Depth(next,modal,owner,pid)&&IsWindowVisible(next)&&IsWindowEnabled(next)&&Style(next,out nextStyle)&&(nextStyle&TabStop)!=0;
                r.ForwardTabExact=(r.ForwardToTarget||r.ForwardToInner||r.ForwardToEdit)&&r.TabStopExact&&GetParent(target)==labelParent;
                if(!r.ForwardTabExact)return r;
                if(!ActiveChild(edit,modal,owner,pid,"edit")||!Style(edit,out editStyle)||(editStyle&(EditReadOnly|EditPassword|EditMultiline))!=0)return r;
                if(r.OuterRelation||r.ComboRelation){
                    var again=ObserveCombo(parent,edit,modal,owner,pid);
                    if(again.Inner!=r.Relation.Inner||again.Outer!=r.Relation.Outer||again.InnerId!=r.Relation.InnerId||again.OuterId!=r.Relation.OuterId||
                        (r.OuterRelation?!again.OuterPositive:!again.InfoPositive))return r;
                }
                r.Positive=Depth(target,modal,owner,pid)&&Depth(sibling,modal,owner,pid)&&Depth(next,modal,owner,pid)&&
                    GetParent(sibling)==labelParent&&GetParent(target)==labelParent&&
                    GetNextDlgTabItem(labelParent,sibling,false)==next&&IsWindowVisible(next)&&IsWindowEnabled(next)&&
                    Style(next,out nextStyle)&&(nextStyle&TabStop)!=0&&FilenameCaption(Caption(sibling,modal,owner,pid,"static"));
                return r;
            }
            uint siblingStyle;if(!Style(sibling,out siblingStyle)||(siblingStyle&(Group|TabStop))==(Group|TabStop)){r.LabelSearch="group-or-unproved-style";return r;}
        }
        r.LabelSearch="bounded-stop";return r;
    }
    public sealed class NativeFilenameObservation {
        public int Visited {get;internal set;} public int EditCount {get;internal set;} public int Visible {get;internal set;} public int ComboCount {get;internal set;} public int ComboExCount {get;internal set;} public int StaticCount {get;internal set;} public int DirectUiCount {get;internal set;} public bool Complete {get;internal set;}
        public NativeEditObservation[] Edits {get;internal set;} public NativeEditObservation[] Positive {get;internal set;}
    }
    public static NativeFilenameObservation ObserveFilename(IntPtr modal,IntPtr owner,uint pid) {
        var r=new NativeFilenameObservation();var edits=new List<NativeEditObservation>();var positive=new List<NativeEditObservation>();
        var seen=new HashSet<IntPtr>();var candidates=new List<IntPtr>();bool bounded=true;
        if(Modal(modal,owner,pid)){
            // Enumerate only raw child HWND identities/class, never text of
            // arbitrary windows or the file list. Any foreign/deep/duplicate
            // child or count overflow makes this bounded observation invalid.
            EnumProc callback=(hwnd,param)=>{
                if(++r.Visited>128||!seen.Add(hwnd)||!Depth(hwnd,modal,owner,pid)){bounded=false;return false;}
                if(IsWindowVisible(hwnd))++r.Visible;
                switch(Kind(hwnd)) {
                    case "edit": candidates.Add(hwnd);break;
                    case "combo": ++r.ComboCount;break;
                    case "comboex": ++r.ComboExCount;break;
                    case "static": ++r.StaticCount;break;
                    case "directui": ++r.DirectUiCount;break;
                }
                return true;
            };
            EnumChildWindows(modal,callback,IntPtr.Zero);
            r.Complete=bounded&&r.Visited>0&&Modal(modal,owner,pid);
            if(r.Complete){
                foreach(var edit in candidates){
                    if(!Depth(edit,modal,owner,pid)){r.Complete=false;break;}
                    var item=ObserveEdit(edit,modal,owner,pid);edits.Add(item);if(item.Positive)positive.Add(item);
                }
                r.Complete=r.Complete&&Modal(modal,owner,pid);
            }
        }
        r.EditCount=candidates.Count;r.Edits=edits.ToArray();r.Positive=positive.ToArray();return r;
    }

    [DllImport("user32.dll", EntryPoint="SendMessageTimeoutW", CharSet=CharSet.Unicode, ExactSpelling=true)]
    static extern IntPtr SetTextMessage(IntPtr hwnd,uint msg,UIntPtr wparam,[MarshalAs(UnmanagedType.LPWStr)] string text,uint flags,uint timeout,out UIntPtr result);

    // The following fixture-only admission/action layer uses the actual
    // v3 positively observed ComboBoxEx child relations. The old native
    // UIA provider does not expose those control names/HWNDs. No fallback
    // to an unnamed UIA Edit/Button, historical IDs or broad input.
    static bool ExactOpenCaption(string expected) {return expected=="Select standalone lab JSON"||expected=="Select standalone memory JSON";}
    static bool ExpectedButtonCaption(string expected,string caption) {
        if(ExactOpenCaption(expected))return String.Equals(expected,caption,StringComparison.Ordinal);
        // Win32 mnemonic marker does not change the Save command's caption.
        return expected=="Save"&&(caption=="Save"||caption=="&Save");
    }
    static bool ValidExpected(string expected) {return ExactOpenCaption(expected)||expected=="Save";}
    static bool UniqueModal(IntPtr modal,IntPtr owner,uint pid) {
        if(!Modal(modal,owner,pid))return false;
        var seen=Observe(pid,owner);
        return seen.Complete&&seen.Dialogs.Length==1&&seen.Dialogs[0]==modal&&Modal(modal,owner,pid);
    }
    static IntPtr PositiveButton(IntPtr modal,IntPtr owner,uint pid,string expected) {
        if(!ValidExpected(expected)||!UniqueModal(modal,owner,pid))return IntPtr.Zero;
        var actual=Default(modal,owner,pid);var child=Child(actual.IdOkHwnd,modal,owner,pid);
        if(!actual.QueryOk||!actual.HasDefault||actual.Id!=1||!child.Exact||!child.Direct||child.Id!=1||
            child.Class!="button"||!child.Visible||!child.Enabled||!ExpectedButtonCaption(expected,Caption(actual.IdOkHwnd,modal,owner,pid,"button")))return IntPtr.Zero;
        var after=Child(actual.IdOkHwnd,modal,owner,pid);
        return after.Exact&&after.Direct&&after.Id==1&&after.Class=="button"&&after.Visible&&after.Enabled&&
            UniqueModal(modal,owner,pid)&&GetDlgItem(modal,1)==actual.IdOkHwnd?actual.IdOkHwnd:IntPtr.Zero;
    }
    static bool ExactProvenFilename(NativeEditObservation item) {
        // Only the actual double-positive modern ComboBoxEx route observed on
        // hosted Windows is action authority. Other diagnostic positives
        // (e.g. a legacy standard Edit) never become a fixture fallback.
        return item!=null&&item.Positive&&item.Active&&item.WritableOrdinary&&item.OuterRelation&&
            item.Relation!=null&&item.Relation.OuterPositive&&item.Relation.OuterComboExact&&item.Relation.OuterEditExact&&
            item.Relation.InnerExact&&item.Relation.InnerVisible&&item.Relation.InnerEnabled&&item.Relation.DirectEditParent&&
            item.Relation.OuterExact&&item.Relation.OuterVisible&&item.Relation.OuterEnabled&&item.Relation.DirectInnerParent&&
            item.TargetClass=="comboex"&&item.TabTarget==item.Relation.Outer&&item.Edit!=IntPtr.Zero&&item.Label!=IntPtr.Zero&&
            item.ForwardTarget!=IntPtr.Zero&&item.TabStopExact&&item.StaticLabelExact&&item.ExpectedFilenameCaption&&item.ForwardTabExact&&
            (item.ForwardTarget==item.TabTarget||item.ForwardTarget==item.Relation.Inner||item.ForwardTarget==item.Edit);
    }
    static bool SameFilename(NativeEditObservation a,NativeEditObservation b) {
        return ExactProvenFilename(a)&&ExactProvenFilename(b)&&a.Edit==b.Edit&&a.TabTarget==b.TabTarget&&a.Label==b.Label&&
            a.ForwardTarget==b.ForwardTarget&&a.EditId==b.EditId&&a.ParentId==b.ParentId&&a.TargetId==b.TargetId&&a.LabelId==b.LabelId&&
            a.Relation.Inner==b.Relation.Inner&&a.Relation.Outer==b.Relation.Outer&&
            a.Relation.InnerId==b.Relation.InnerId&&a.Relation.OuterId==b.Relation.OuterId;
    }
    public sealed class Binding {
        internal Binding(IntPtr modal,IntPtr owner,uint pid,string expected,IntPtr button,NativeEditObservation filename) {
            Modal=modal;Owner=owner;Pid=pid;Expected=expected;Button=button;Filename=filename;
        }
        public IntPtr Modal {get;} internal IntPtr Owner {get;} internal uint Pid {get;} internal string Expected {get;}
        internal IntPtr Button {get;} internal NativeEditObservation Filename {get;}
    }
    public sealed class Admission {
        public bool FirstComplete {get;internal set;} public bool SecondComplete {get;internal set;}
        public int FirstPositive {get;internal set;} public int SecondPositive {get;internal set;}
        public bool FirstButton {get;internal set;} public bool SecondButton {get;internal set;}
        public bool Stable {get;internal set;} public Binding Bound {get;internal set;}
    }
    public static Admission Qualify(IntPtr modal,IntPtr owner,uint pid,string expected) {
        var result=new Admission();
        if(!ValidExpected(expected)||!UniqueModal(modal,owner,pid))return result;
        var before=PositiveButton(modal,owner,pid,expected);result.FirstButton=before!=IntPtr.Zero;
        if(!UniqueModal(modal,owner,pid))return result;
        var first=ObserveFilename(modal,owner,pid);result.FirstComplete=first.Complete;result.FirstPositive=first.Positive.Length;
        if(!UniqueModal(modal,owner,pid))return result;
        var second=ObserveFilename(modal,owner,pid);result.SecondComplete=second.Complete;result.SecondPositive=second.Positive.Length;
        var after=PositiveButton(modal,owner,pid,expected);result.SecondButton=after!=IntPtr.Zero;
        result.Stable=result.FirstButton&&result.SecondButton&&before==after&&first.Complete&&second.Complete&&
            first.Positive.Length==1&&second.Positive.Length==1&&SameFilename(first.Positive[0],second.Positive[0])&&UniqueModal(modal,owner,pid);
        if(result.Stable)result.Bound=new Binding(modal,owner,pid,expected,after,second.Positive[0]);
        return result;
    }
    static bool SameBinding(Binding a,Binding b) {
        return a!=null&&b!=null&&a.Modal==b.Modal&&a.Owner==b.Owner&&a.Pid==b.Pid&&a.Expected==b.Expected&&
            a.Button==b.Button&&SameFilename(a.Filename,b.Filename);
    }
    static bool Requalify(Binding bound) {
        return bound!=null&&SameBinding(bound,Qualify(bound.Modal,bound.Owner,bound.Pid,bound.Expected).Bound);
    }
    static bool ValidFixtureText(string path) {
        // Caller separately admits ONLY the two exact hosted private
        // Open paths and checks source hashes. This bounds the
        // only native string ever sent/read, not a generic path selector.
        return !String.IsNullOrEmpty(path)&&path.Length<=2048&&path.IndexOf('\0')<0;
    }
    static bool CurrentFilename(Binding bound) {
        return bound!=null&&UniqueModal(bound.Modal,bound.Owner,bound.Pid)&&
            SameFilename(bound.Filename,ObserveEdit(bound.Filename.Edit,bound.Modal,bound.Owner,bound.Pid))&&
            UniqueModal(bound.Modal,bound.Owner,bound.Pid);
    }
    static bool ReadExactPath(Binding bound,string path) {
        if(!ValidFixtureText(path)||!CurrentFilename(bound))return false;
        // Room for an extra character and the terminator prevents a
        // truncated matching prefix from passing. Never emit/read other
        // control values or log the filename, even on refusal.
        var buffer=new StringBuilder(path.Length+2);UIntPtr result;
        return QueryText(bound.Filename.Edit,0x000d,(UIntPtr)buffer.Capacity,buffer,QueryFlags,1000,out result)!=IntPtr.Zero&&
            result.ToUInt64()==(ulong)path.Length&&String.Equals(buffer.ToString(),path,StringComparison.Ordinal)&&
            CurrentFilename(bound);
    }
    public static bool SetExactPath(Binding bound,string path) {
        if(bound==null||!ExactOpenCaption(bound.Expected)||!ValidFixtureText(path)||!Requalify(bound)||!CurrentFilename(bound))return false;
        UIntPtr result;
        // Exactly one WM_SETTEXT on the independently verified native Edit.
        // System message (<WM_USER) has documented cross-process string marshalling.
        if(SetTextMessage(bound.Filename.Edit,0x000c,UIntPtr.Zero,path,QueryFlags,1000,out result)==IntPtr.Zero||result.ToUInt64()!=1)return false;
        return Requalify(bound)&&ReadExactPath(bound,path);
    }
    public static bool ClickExactPath(Binding bound,string path) {
        if(bound==null||!ExactOpenCaption(bound.Expected)||!ValidFixtureText(path)||!Requalify(bound)||!ReadExactPath(bound,path)||
            PositiveButton(bound.Modal,bound.Owner,bound.Pid,bound.Expected)!=bound.Button||
            !UniqueModal(bound.Modal,bound.Owner,bound.Pid))return false;
        UIntPtr result;
        // BM_CLICK has no result value and may destroy the real affirmative
        // dialog. Do NOT retry, synthesize WM_COMMAND/global keys, or treat
        // transport as the successful import/save. The existing actual app
        // receipts and byte checks after this exact action are mandatory.
        // Do not request SMTO_ERRORONEXIT for an intentionally closing dialog.
        if(QueryMessage(bound.Button,0x00f5,UIntPtr.Zero,IntPtr.Zero,0x03,2000,out result)==IntPtr.Zero)return false;
        var after=Observe(bound.Pid,bound.Owner);
        return after.Complete&&(after.Dialogs.Length==0||(after.Dialogs.Length==1&&after.Dialogs[0]==bound.Modal&&Modal(bound.Modal,bound.Owner,bound.Pid)));
    }
}
// Hosted fixture only. Observe the actual Documents directory and exact new
// own filename; cleanup marks only that same single-link, no-ADS, hash/ID
// verified held file for deletion. No recursive or arbitrary cleanup path.
public static class GgeOwnedDocumentsExport {
    [StructLayout(LayoutKind.Sequential)] struct FileInfo {
        public uint Attributes; public System.Runtime.InteropServices.ComTypes.FILETIME Created, Accessed, Written;
        public uint Volume, LengthHigh, LengthLow, Links, IndexHigh, IndexLow;
    }
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode, ExactSpelling=true, SetLastError=true)]
    static extern Microsoft.Win32.SafeHandles.SafeFileHandle CreateFileW(string path,uint access,uint share,IntPtr security,uint disposition,uint flags,IntPtr template);
    [DllImport("kernel32.dll", ExactSpelling=true, SetLastError=true)] [return: MarshalAs(UnmanagedType.Bool)]
    static extern bool GetFileInformationByHandle(Microsoft.Win32.SafeHandles.SafeFileHandle file,out FileInfo info);
    [DllImport("kernel32.dll", ExactSpelling=true, SetLastError=true)] [return: MarshalAs(UnmanagedType.Bool)]
    static extern bool GetFileInformationByHandleEx(Microsoft.Win32.SafeHandles.SafeFileHandle file,int kind,[Out] byte[] info,uint size);
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode, ExactSpelling=true, SetLastError=true)]
    static extern uint GetFinalPathNameByHandleW(Microsoft.Win32.SafeHandles.SafeFileHandle file,StringBuilder path,uint size,uint flags);
    [DllImport("kernel32.dll", ExactSpelling=true, SetLastError=true)] [return: MarshalAs(UnmanagedType.Bool)]
    static extern bool SetFileInformationByHandle(Microsoft.Win32.SafeHandles.SafeFileHandle file,int kind,ref byte data,uint size);
    const uint OpenExisting=3, ShareRead=1, ShareWrite=2, ReadAttributes=0x80,
        GenericRead=0x80000000, DeleteAccess=0x10000, OpenReparse=0x00200000, BackupSemantics=0x02000000;
    static bool ExactName(string documents,string leaf) {
        return !String.IsNullOrEmpty(documents)&&System.IO.Path.IsPathFullyQualified(documents)&&
            String.Equals(System.IO.Path.GetFullPath(documents),documents,StringComparison.Ordinal)&&
            System.Text.RegularExpressions.Regex.IsMatch(leaf??"",@"\A(?:gge-owned-import-[0-9a-f]{32}\.json|gge-owned-timing-[0-9a-f]{32}\.csv)\z");
    }
    static bool ExactFinal(Microsoft.Win32.SafeHandles.SafeFileHandle file,string path) {
        var name=new StringBuilder(32768);uint count=GetFinalPathNameByHandleW(file,name,(uint)name.Capacity,0);
        return count>0&&count<(uint)name.Capacity&&String.Equals(name.ToString(),@"\\?\"+path,StringComparison.Ordinal);
    }
    static string Identity(Microsoft.Win32.SafeHandles.SafeFileHandle file,string path,bool directory,out ulong length) {
        length=0;
        if(file==null||file.IsInvalid||!ExactFinal(file,path)||!GetFileInformationByHandle(file,out FileInfo info)||
            (info.Attributes&(0x40u|0x400u))!=0||((info.Attributes&0x10u)!=0)!=directory||(!directory&&info.Links!=1))return null;
        var id=new byte[24];if(!GetFileInformationByHandleEx(file,18,id,(uint)id.Length))return null; // FileIdInfo
        bool nonzero=false;for(int i=8;i<24;i++)nonzero|=id[i]!=0;if(!nonzero)return null;
        length=((ulong)info.LengthHigh<<32)|info.LengthLow;
        return Convert.ToHexString(id);
    }
    static bool DefaultStream(Microsoft.Win32.SafeHandles.SafeFileHandle file,ulong length) {
        var record=new byte[16384]; // bounded FILE_STREAM_INFO; any other stream refuses
        return GetFileInformationByHandleEx(file,7,record,(uint)record.Length)&&BitConverter.ToUInt32(record,0)==0&&
            BitConverter.ToUInt32(record,4)==14&&BitConverter.ToInt64(record,8)>=0&&unchecked((ulong)BitConverter.ToInt64(record,8))==length&&
            BitConverter.ToInt64(record,16)>=0&&System.Text.Encoding.Unicode.GetString(record,24,14)=="::$DATA";
    }
    static Microsoft.Win32.SafeHandles.SafeFileHandle OpenDirectory(string path) {
        return CreateFileW(path,ReadAttributes,ShareRead|ShareWrite,IntPtr.Zero,OpenExisting,OpenReparse|BackupSemantics,IntPtr.Zero);
    }
    public static string DirectoryIdentity(string path) {
        using(var directory=OpenDirectory(path))return Identity(directory,path,true,out _);
    }
    public sealed class Receipt { public string Id {get;internal set;} public string Hash {get;internal set;} public ulong Length {get;internal set;} }
    static Receipt Check(string documents,string directoryId,string leaf,ulong expectedLength,string expectedHash,string expectedId,bool delete) {
        if(!ExactName(documents,leaf)||String.IsNullOrEmpty(directoryId)||expectedLength==0||expectedLength>262144||String.IsNullOrEmpty(expectedHash))return null;
        using(var directory=OpenDirectory(documents)){
            if(Identity(directory,documents,true,out _)!=directoryId)return null;
            string path=System.IO.Path.Combine(documents,leaf);
            using(var file=CreateFileW(path,GenericRead|(delete?DeleteAccess:0),ShareRead,IntPtr.Zero,OpenExisting,OpenReparse,IntPtr.Zero)){
                string id=Identity(file,path,false,out ulong length);
                if(id==null||length!=expectedLength||(expectedId!=null&&id!=expectedId)||!DefaultStream(file,length))return null;
                using(var stream=new System.IO.FileStream(file,System.IO.FileAccess.Read)){
                    string hash=Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(stream));
                    if(hash!=expectedHash||stream.Length!=(long)length||Identity(file,path,false,out ulong again)!=id||again!=length||
                        !DefaultStream(file,length)||Identity(directory,documents,true,out _)!=directoryId)return null;
                    if(delete){
                        byte disposition=1; // FileDispositionInfo, exact held own file only
                        if(expectedId==null||!SetFileInformationByHandle(file,4,ref disposition,1))return null;
                    }
                    return new Receipt{Id=id,Hash=hash,Length=length};
                }
            }
        }
    }
    public static Receipt Observe(string documents,string directoryId,string leaf,ulong expectedLength,string expectedHash) {
        return Check(documents,directoryId,leaf,expectedLength,expectedHash,null,false);
    }
    public static bool DeleteExact(string documents,string directoryId,string leaf,ulong expectedLength,string expectedHash,string expectedId) {
        return expectedId!=null&&Check(documents,directoryId,leaf,expectedLength,expectedHash,expectedId,true)!=null;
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
$source=Join-Path $work 'standalone.json';$bad=Join-Path $work 'malformed.json';$memorySource=Join-Path $work 'standalone-memory.json'
# The production accessible route writes ONLY a new filename in the actual
# current-user Documents Known Folder. No fixture-specific destination hook.
$documents=[Environment]::GetFolderPath([Environment+SpecialFolder]::MyDocuments)
$exportLeaf='gge-owned-import-'+[Guid]::NewGuid().ToString('N')+'.json'
$csvLeaf='gge-owned-timing-'+[Guid]::NewGuid().ToString('N')+'.csv'
if([string]::IsNullOrWhiteSpace($documents) -or [IO.Path]::GetFullPath($documents) -cne $documents){throw 'Expected actual ordinary current-user Documents directory.'}
$saved=Join-Path $documents $exportLeaf
$csvSaved=Join-Path $documents $csvLeaf
function Assert-DocumentsFixture {
    if([Environment]::GetFolderPath([Environment+SpecialFolder]::MyDocuments) -cne $documents -or [IO.Path]::GetDirectoryName($saved) -cne $documents -or [IO.Path]::GetDirectoryName($csvSaved) -cne $documents){throw 'Known Folder mapping changed; preserve any output.'}
    $ancestor=Get-Item -LiteralPath $documents
    while($null -ne $ancestor){
        if($ancestor -isnot [System.IO.DirectoryInfo] -or ($ancestor.Attributes -band [IO.FileAttributes]::Directory) -eq 0 -or ($ancestor.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Documents ancestor is not ordinary; refuse fixture.'}
        $ancestor=$ancestor.Parent
    }
    if([GgeOwnedDocumentsExport]::DirectoryIdentity($documents) -cne $documentsId){throw 'Documents native directory identity changed; preserve any output.'}
}
$documentsId=[GgeOwnedDocumentsExport]::DirectoryIdentity($documents)
if($null -eq $documentsId -or (Test-Path -LiteralPath $saved) -or (Test-Path -LiteralPath $csvSaved)){throw 'Expected exact ordinary Documents and absent unique export leaves.'}
Assert-DocumentsFixture
$exportReceipt=$null;$csvReceipt=$null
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
$csvLines=@('scope,source_authentication,backend,feature_level,effect,frame_index,pass_index,outcome,reason,start_tick,end_tick,frequency_hz,elapsed_ns')
foreach($row in $rows){
    $o=$row.outcome
    $columns=@('standalone_owned_lab','source_unauthenticated',$observation.lab.observation.adapter.backend,$observation.lab.observation.adapter.feature_level,$row.effect,[string]$row.frame_index,[string]$row.pass_index,$o.status)
    if($o.status -ceq 'interval'){$tail=@('',[string]$o.start_tick,[string]$o.end_tick,[string]$o.frequency_hz,[string]$o.elapsed_ns)}
    else{$tail=@([string]$o.reason,'','','','')}
    if($columns.Count -ne 8 -or $tail.Count -ne 5){throw 'Expected exact closed CSV column count.'}
    $csvLines+=(($columns+$tail) -join ',')
}
$expectedCsv=($csvLines -join "`r`n")+"`r`n"
$csvBytes=[Text.Encoding]::UTF8.GetBytes($expectedCsv)
$csvLength=$csvBytes.Length
$csvHash=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($csvBytes))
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
# Actual separate owned WARP invocation, not synthetic hardware numbers.
$memoryLines=@(& $recorder.FullName --warp --video-memory)
if($LASTEXITCODE -ne 0 -or $memoryLines.Count -ne 1 -or [Text.Encoding]::UTF8.GetByteCount([string]$memoryLines[0]) -gt 4096){throw 'Expected one bounded actual WARP memory JSON line.'}
$memoryText=[string]$memoryLines[0]
$memory=ConvertFrom-Json -InputObject $memoryText -Depth 16 -AsHashtable
if($memory.Count -ne 6 -or $memory.schema -cne 'owned_video_memory_v1' -or $memory.scope -cne 'owned_d3d11_process_node0' -or $memory.producer -cne 'owned_g01_diagnostic' -or
   $memory.sample_boundary -cne 'after_owned_submissions_and_bounded_profile_collection' -or $memory.requested_driver -cne 'warp' -or
   $memory.observation.Count -ne 3 -or $memory.observation.status -cne 'unavailable' -or $memory.observation.observed_adapter -cne 'software' -or
   $memory.observation.reason.Count -ne 1 -or $memory.observation.reason.kind -cne 'software_adapter'){throw 'Actual WARP memory receipt must be closed and nonnumeric.'}
Write-NewFixture $memorySource ($memoryText+"`n")
$memoryHash=(Get-FileHash -LiteralPath $memorySource -Algorithm SHA256).Hash
$script:process=$null;$script:hwnd=0L;$script:english=$false;$script:importStage='startup';$startupLog=$null;$ok=$false
$script:modalExpectedButton=$null;$script:modalProviderShown=$false;$script:modalWaitProbe=$null;$script:retainedModalHwnd=0L
$clipBefore=Get-Clipboard -Raw
$desc=[Windows.Automation.TreeScope]::Descendants
function Find-Id($doc,[string]$id){
    $condition=[Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::AutomationIdProperty,$id)
    $all=$doc.FindAll($desc,$condition)
    if($all.Count -gt 1){throw "Ambiguous exact owned UIA control: $id"}
    if($all.Count -eq 1){return $all[0]}
    return $null
}
# Directly ask the provider of an already retained, exact visible owned HWND.
# The shared strict initial main discovery remains unchanged, but never
# re-enumerate all of the process's top-level helpers once it is bound.
function Read-RetainedRoot([long]$nativeHwnd) {
    Assert-GgeUiaProcess $script:process $manager.FullName
    $native=[IntPtr]$nativeHwnd
    if(![GgeOwnedNativeWindows]::Owns($native,[uint32]$script:process.Id) -or
       ![GgeOwnedNativeWindows]::IsWindowVisible($native)){return $null}
    try {
        $element=[Windows.Automation.AutomationElement]::FromHandle($native)
        if($null -eq $element -or $element.Current.ProcessId -ne $script:process.Id -or
           [long]$element.Current.NativeWindowHandle -ne $nativeHwnd -or
           ![GgeOwnedNativeWindows]::Owns($native,[uint32]$script:process.Id) -or
           ![GgeOwnedNativeWindows]::IsWindowVisible($native)){return $null}
        Assert-GgeUiaProcess $script:process $manager.FullName
        return $element
    }catch [Windows.Automation.ElementNotAvailableException]{return $null}
}
function Read-Document {
    if($script:hwnd -eq 0){
        $docs=@(foreach($window in (Get-OwnedUiaRoots $script:process $manager.FullName)){
            $doc=Find-OwnedDocument $window.Root 'manager-main'
            if($null -ne $doc){[pscustomobject]@{Doc=$doc;Hwnd=$window.Hwnd}}
        })
    }else{
        $retainedRoot=Read-RetainedRoot $script:hwnd
        if($null -eq $retainedRoot){return $null}
        $retainedDoc=Find-OwnedDocument $retainedRoot 'manager-main'
        if($null -eq $retainedDoc){return $null}
        $docs=@([pscustomobject]@{Doc=$retainedDoc;Hwnd=$script:hwnd})
    }
    if($docs.Count -gt 1){throw 'Ambiguous owned Manager workspace.'}
    if($docs.Count -ne 1){return $null}
    $doc=$docs[0].Doc
    $off=Find-Id $doc 'engine-status';$lab=Find-Id $doc 'lab-status';$install=Find-Id $doc 'game-install'
    $engine=if($script:english){'Engine disconnected'}else{'Движок не подключён'}
    $peer=if($script:english){'No lab connection.'}else{'Нет соединения со стендом.'}
    if($null -eq $off -or $null -eq $lab -or $null -eq $install -or $off.Current.Name -cne $engine -or $lab.Current.Name -cne $peer){return $null}
    if($install.Current.IsEnabled -or $null -ne (Find-Id $doc 'lab-session') -or $null -ne (Find-Id $doc 'lab-ack')){throw 'Imported file must never acquire live/game authority.'}
    if($script:hwnd -eq 0){
        $script:hwnd=$docs[0].Hwnd
        Write-Host 'UIA_IMPORT_STAGE main-bound'
    }
    return $doc
}
function Show-ModalObservation($observation) {
    Write-Host "UIA_IMPORT_DIAG stage=$script:importStage retainedMain=$($script:hwnd -ne 0) ownerValid=$($observation.OwnerValid) complete=$($observation.Complete) samePid=$($observation.SamePid) visible=$($observation.Visible) class32770=$($observation.DialogClass) directOwner=$($observation.DirectOwner)"
}
# Failure-only provider diagnostics. Observe only the one retained, visible,
# direct-owned native #32770. No other PID's name, value, file list, path,
# automation ID or pattern is queried. Counts/booleans use closed labels;
# alternate view/ID observations can NEVER become admission or an action.
function Test-DiagnosticModal([long]$nativeHwnd) {
    Assert-GgeUiaProcess $script:process $manager.FullName
    return ([GgeOwnedNativeWindows]::Owns([IntPtr]$script:hwnd,[uint32]$script:process.Id) -and
            [GgeOwnedNativeWindows]::IsWindowVisible([IntPtr]$script:hwnd) -and
            [GgeOwnedNativeWindows]::Owns([IntPtr]$nativeHwnd,[uint32]$script:process.Id) -and
            [GgeOwnedNativeWindows]::IsWindowVisible([IntPtr]$nativeHwnd) -and
            [GgeOwnedLabDialog]::IsOwnedFileDialog([IntPtr]$nativeHwnd,[IntPtr]$script:hwnd))
}
function Show-ModalView($modalRoot,$walker,[string]$view,[long]$nativeHwnd,[string]$expectedButton) {
    $counts=[ordered]@{
        visited=0;foreign=0;contentPruned=0;buttons=0;exactButtons=0;invokeButtons=0;exactInvokeButtons=0;exactEnabledInvokeButtons=0
        buttonId1=0;defaultOpenButtons=0;defaultSaveButtons=0;edits=0;exactEdits=0;valueEdits=0;exactValueEdits=0
        exactWritableEdits=0;exactEnabledWritableEdits=0;editId1001=0;editId1148=0;writableEditId1001=0;writableEditId1148=0
        comboId1148=0;editsUnderCombo1148=0;writableEditsUnderCombo1148=0
    }
    $complete=$true;$depthLimited=$false
    $timer=[Diagnostics.Stopwatch]::StartNew()
    $stack=[Collections.Generic.Stack[object]]::new()
    try {
        if(!(Test-DiagnosticModal $nativeHwnd)){$complete=$false}else{
            $first=$walker.GetFirstChild($modalRoot)
            if($null -ne $first){$stack.Push([pscustomobject]@{Node=$first;Depth=1;ParentCombo1148=$false})}
            while($stack.Count -gt 0){
                if($counts.visited -ge 256 -or $timer.ElapsedMilliseconds -ge 2000 -or !(Test-DiagnosticModal $nativeHwnd)){$complete=$false;break}
                $entry=$stack.Pop();$node=$entry.Node;$counts.visited++
                $owned=$node.Current.ProcessId -eq $script:process.Id
                # The sibling traversal stays inside this bounded modal tree;
                # a foreign node is counted only by PID and never descended.
                $next=$walker.GetNextSibling($node)
                if($null -ne $next){$stack.Push([pscustomobject]@{Node=$next;Depth=$entry.Depth;ParentCombo1148=$entry.ParentCombo1148})}
                if(!$owned){$counts.foreign++;continue}
                $role=$node.Current.ControlType;$isCombo1148=$false
                if($role -eq [Windows.Automation.ControlType]::Button){
                    $counts.buttons++
                    $exact=$node.Current.Name -ceq $expectedButton
                    if($exact){$counts.exactButtons++}
                    if($node.Current.AutomationId -ceq '1'){$counts.buttonId1++}
                    if($node.Current.Name -ceq 'Open'){$counts.defaultOpenButtons++}
                    if($node.Current.Name -ceq 'Save'){$counts.defaultSaveButtons++}
                    $pattern=$null
                    if($node.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern,[ref]$pattern)){
                        $counts.invokeButtons++
                        if($exact){$counts.exactInvokeButtons++;if($node.Current.IsEnabled){$counts.exactEnabledInvokeButtons++}}
                    }
                }elseif($role -eq [Windows.Automation.ControlType]::Edit){
                    $counts.edits++
                    $exact=$node.Current.Name -cin @('File name:','File name')
                    $id1001=$node.Current.AutomationId -ceq '1001';$id1148=$node.Current.AutomationId -ceq '1148'
                    if($exact){$counts.exactEdits++}
                    if($id1001){$counts.editId1001++};if($id1148){$counts.editId1148++}
                    if($entry.ParentCombo1148){$counts.editsUnderCombo1148++}
                    $pattern=$null
                    if($node.TryGetCurrentPattern([Windows.Automation.ValuePattern]::Pattern,[ref]$pattern)){
                        $counts.valueEdits++
                        if($exact){$counts.exactValueEdits++}
                        # IsReadOnly only; never read the actual filename Value.
                        if(!$pattern.Current.IsReadOnly){
                            if($exact){$counts.exactWritableEdits++;if($node.Current.IsEnabled){$counts.exactEnabledWritableEdits++}}
                            if($id1001){$counts.writableEditId1001++};if($id1148){$counts.writableEditId1148++}
                            if($entry.ParentCombo1148){$counts.writableEditsUnderCombo1148++}
                        }
                    }
                }elseif($role -eq [Windows.Automation.ControlType]::ComboBox){
                    $isCombo1148=$node.Current.AutomationId -ceq '1148'
                    if($isCombo1148){$counts.comboId1148++}
                }
                # File-list/navigation content is deliberately not traversed.
                if($role -in @([Windows.Automation.ControlType]::List,[Windows.Automation.ControlType]::ListItem,[Windows.Automation.ControlType]::DataGrid,[Windows.Automation.ControlType]::DataItem,[Windows.Automation.ControlType]::Tree,[Windows.Automation.ControlType]::TreeItem)){
                    $counts.contentPruned++;continue
                }
                $child=$walker.GetFirstChild($node)
                if($null -ne $child){
                    if($entry.Depth -ge 16){$depthLimited=$true}else{
                        $stack.Push([pscustomobject]@{Node=$child;Depth=($entry.Depth+1);ParentCombo1148=($entry.ParentCombo1148 -or $isCombo1148)})
                    }
                }
            }
        }
        if($depthLimited -or $counts.contentPruned -gt 0 -or $counts.foreign -gt 0 -or $timer.ElapsedMilliseconds -ge 2000 -or !(Test-DiagnosticModal $nativeHwnd)){$complete=$false}
    }catch{$complete=$false}
    $fields=($counts.GetEnumerator() | ForEach-Object {"$($_.Key)=$($_.Value)"}) -join ' '
    Write-Host "UIA_IMPORT_PROVIDER stage=$script:importStage view=$view complete=$complete depthLimited=$depthLimited $fields"
}
function Show-ModalProviderDiagnostic([long]$nativeHwnd,[string]$expectedButton) {
    $present=$false;$pidExact=$false;$handleExact=$false;$ownerStillExact=$false
    $rootElement=$null
    try {
        if(Test-DiagnosticModal $nativeHwnd){
            $rootElement=[Windows.Automation.AutomationElement]::FromHandle([IntPtr]$nativeHwnd)
            $present=$null -ne $rootElement
            if($present){
                $pidExact=$rootElement.Current.ProcessId -eq $script:process.Id
                if($pidExact){$handleExact=[long]$rootElement.Current.NativeWindowHandle -eq $nativeHwnd}
            }
            $ownerStillExact=Test-DiagnosticModal $nativeHwnd
        }
    }catch{}
    Write-Host "UIA_IMPORT_PROVIDER stage=$script:importStage rootPresent=$present rootPidExact=$pidExact rootHwndExact=$handleExact ownerStillExact=$ownerStillExact"
    if(!$present -or !$pidExact -or !$handleExact -or !$ownerStillExact){return}
    Show-ModalView $rootElement ([Windows.Automation.TreeWalker]::ControlViewWalker) 'control' $nativeHwnd $expectedButton
    Show-ModalView $rootElement ([Windows.Automation.TreeWalker]::RawViewWalker) 'raw' $nativeHwnd $expectedButton
}
function Show-ImportedMainStatus {
    # Failure-only closed state observations of the exact retained main;
    # never log arbitrary provider text, selected paths or report values.
    try{
        if($script:hwnd -eq 0){Write-Host "UIA_IMPORT_MAIN stage=$script:importStage documentExact=False";return}
        $doc=Read-Document
        if($null -eq $doc){Write-Host "UIA_IMPORT_MAIN stage=$script:importStage documentExact=False";return}
        $statusNode=Find-Id $doc 'imported-lab-status'
        $saveNode=Find-Id $doc 'imported-lab-save'
        $staleNode=Find-Id $doc 'stale-action'
        $statusExact=$null -ne $statusNode -and $statusNode.Current.ProcessId -eq $script:process.Id
        $saveEnabled=$null -ne $saveNode -and $saveNode.Current.ProcessId -eq $script:process.Id -and
            $saveNode.Current.ControlType -eq [Windows.Automation.ControlType]::Button -and
            $saveNode.Current.Name -ceq 'Save new imported JSON' -and $saveNode.Current.IsEnabled
        $staleAction=$null -ne $staleNode -and $staleNode.Current.ProcessId -eq $script:process.Id
        $copyRequested=$statusExact -and $statusNode.Current.Name -ceq 'Imported JSON copy requested.'
        $choosingExport=$statusExact -and $statusNode.Current.Name -ceq 'Choose a new JSON destination.'
        $refused=$statusExact -and $statusNode.Current.Name -ceq 'Operation refused; source and existing files unchanged.'
        $writing=$statusExact -and $statusNode.Current.Name -ceq 'Saving new JSON…'
        $savedStatus=$statusExact -and $statusNode.Current.Name -ceq 'New file saved and verified.'
        Write-Host "UIA_IMPORT_MAIN stage=$script:importStage documentExact=True statusExact=$statusExact copyRequested=$copyRequested choosingExport=$choosingExport refused=$refused writing=$writing saved=$savedStatus staleAction=$staleAction saveEnabled=$saveEnabled"
    }catch{Write-Host "UIA_IMPORT_MAIN stage=$script:importStage observation=unavailable"}
}
function Show-ImportDiagnostic {
    try {
        if($null -eq $script:process){return}
        Assert-GgeUiaProcess $script:process $manager.FullName
        Show-ImportedMainStatus
        $observation=[GgeOwnedLabDialog]::Observe([uint32]$script:process.Id,[IntPtr]$script:hwnd)
        Show-ModalObservation $observation
        if($null -ne $script:modalExpectedButton -and !$script:modalProviderShown){
            $script:modalProviderShown=$true
            if($null -ne $script:modalWaitProbe){
                Write-Host "UIA_IMPORT_PROVIDER stage=$script:importStage lastModalEligible=$($script:modalWaitProbe.Eligible) lastRootMatched=$($script:modalWaitProbe.RootMatched) lastExactButtons=$($script:modalWaitProbe.Buttons) lastExactEdits=$($script:modalWaitProbe.Edits)"
                Write-Host "NATIVE_IMPORT_PROVIDER stage=$script:importStage firstComplete=$($script:modalWaitProbe.NativeFirstComplete) secondComplete=$($script:modalWaitProbe.NativeSecondComplete) firstPositive=$($script:modalWaitProbe.NativeFirstPositive) secondPositive=$($script:modalWaitProbe.NativeSecondPositive) firstAffirmative=$($script:modalWaitProbe.NativeFirstButton) secondAffirmative=$($script:modalWaitProbe.NativeSecondButton) stable=$($script:modalWaitProbe.NativeStable)"
            }
            if($observation.Complete -and $observation.OwnerValid -and $observation.Dialogs.Count -eq 1 -and
               ($script:retainedModalHwnd -eq 0 -or $observation.Dialogs[0].ToInt64() -eq $script:retainedModalHwnd)){
                Show-ModalProviderDiagnostic ($observation.Dialogs[0].ToInt64()) $script:modalExpectedButton
            }else{Write-Host "UIA_IMPORT_PROVIDER stage=$script:importStage nativeModal=unavailable-or-ambiguous"}
        }
    }catch{Write-Host "UIA_IMPORT_DIAG stage=$script:importStage observation=unavailable"}
}
function Observe-Modal {
    Assert-GgeUiaProcess $script:process $manager.FullName
    $observation=[GgeOwnedLabDialog]::Observe([uint32]$script:process.Id,[IntPtr]$script:hwnd)
    if(!$observation.Complete -or !$observation.OwnerValid -or $observation.Dialogs.Count -gt 1){
        Show-ModalObservation $observation
        throw 'Bounded exact owned visible modal observation refused or ambiguous.'
    }
    return $observation
}
function Wait-Receipt([scriptblock]$predicate,[string]$description,[int]$seconds=30,[string]$receiptKind='UIA'){
    $timer=[Diagnostics.Stopwatch]::StartNew()
    do{
        try{$value=& $predicate;if($null -ne $value -and $value -ne $false){return $value}}catch [Windows.Automation.ElementNotAvailableException]{}
        Start-Sleep -Milliseconds 100
    }while($timer.Elapsed.TotalSeconds -lt $seconds)
    Show-ImportDiagnostic
    throw "Exact owned $receiptKind receipt unavailable: $description"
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
function Read-CopyReadySave {
    # Copy changes LabDiagnostics' rendered binding from Ready to
    # CopyRequested before its clipboard write can be observed. Require the
    # actual freshly rendered status and enabled exact Save in the SAME
    # retained owned document, not arbitrary sleep or a retry on rejection.
    $doc=Read-Document;if($null -eq $doc){return $null}
    $statusNode=Find-Id $doc 'imported-lab-status'
    $sourceNode=Find-Id $doc 'imported-lab-source'
    $saveNode=Find-Id $doc 'imported-lab-save'
    if($null -eq $statusNode -or $null -eq $sourceNode -or $null -eq $saveNode -or
       $statusNode.Current.ProcessId -ne $script:process.Id -or $sourceNode.Current.ProcessId -ne $script:process.Id -or
       $saveNode.Current.ProcessId -ne $script:process.Id -or
       $statusNode.Current.Name -cne 'Imported JSON copy requested.' -or
       $sourceNode.Current.Name -cne 'Unauthenticated source: WARP (software adapter) · D3D11 FL 11_0' -or
       $null -ne (Find-Id $doc 'stale-action') -or
       $saveNode.Current.ControlType -ne [Windows.Automation.ControlType]::Button -or
       $saveNode.Current.Name -cne 'Save new imported JSON' -or !$saveNode.Current.IsEnabled){return $null}
    return $saveNode
}
function Read-DocumentsSave([string]$expectedStatus,[string]$expectedName,[bool]$csv=$false){
    $doc=Read-Document;if($null -eq $doc){return $null}
    $statusNode=Find-Id $doc 'imported-lab-status'
    $sourceNode=Find-Id $doc 'imported-lab-source'
    $nameNode=Find-Id $doc 'imported-lab-export-name'
    $nameStatus=Find-Id $doc 'imported-lab-export-name-status'
    $saveId=if($csv){'imported-lab-save-csv-documents'}else{'imported-lab-save-documents'}
    $otherId=if($csv){'imported-lab-save-documents'}else{'imported-lab-save-csv-documents'}
    $saveLabel=if($csv){'Save new timing CSV in Documents'}else{'Save new JSON in Documents'}
    $saveNode=Find-Id $doc $saveId
    $otherNode=Find-Id $doc $otherId
    foreach($node in @($statusNode,$sourceNode,$nameNode,$nameStatus,$saveNode,$otherNode)){
        if($null -eq $node -or $node.Current.ProcessId -ne $script:process.Id){return $null}
    }
    if($statusNode.Current.Name -cne $expectedStatus -or $sourceNode.Current.Name -cne 'Unauthenticated source: WARP (software adapter) · D3D11 FL 11_0' -or
       $null -ne (Find-Id $doc 'stale-action') -or $nameStatus.Current.Name -cne 'Filename accepted; new file only.' -or
       $nameNode.Current.ControlType -ne [Windows.Automation.ControlType]::Edit -or $nameNode.Current.Name -cne 'New JSON or CSV filename in Documents' -or !$nameNode.Current.IsEnabled -or
       $saveNode.Current.ControlType -ne [Windows.Automation.ControlType]::Button -or $saveNode.Current.Name -cne $saveLabel -or !$saveNode.Current.IsEnabled -or $otherNode.Current.IsEnabled){return $null}
    $value=$nameNode.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern)
    if($value.Current.IsReadOnly -or $value.Current.Value -cne $expectedName){return $null}
    return $saveNode
}
function Invoke-DocumentsSave([string]$expectedStatus,[bool]$csv=$false){
    $leaf=if($csv){$csvLeaf}else{$exportLeaf}
    $saveLabel=if($csv){'Save new timing CSV in Documents'}else{'Save new JSON in Documents'}
    $fresh=Wait-Receipt {Read-DocumentsSave $expectedStatus $leaf $csv} 'exact current Documents filename and fresh bound Save action'
    $current=Read-DocumentsSave $expectedStatus $leaf $csv
    if($null -eq $current -or ![Windows.Automation.Automation]::Compare($fresh,$current) -or
       $fresh.Current.ControlType -ne [Windows.Automation.ControlType]::Button -or $fresh.Current.Name -cne $saveLabel){throw 'Exact current rendered Documents Save changed; no retry.'}
    Assert-DocumentsFixture
    Assert-Current $fresh $script:hwnd
    $fresh.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
}
function Assert-ExpectedFixturePath([string]$caption,[string]$candidatePath){
    # This hosted fixture can name exactly the three private input leaves, never
    # a caller-selected arbitrary destination or any Save modal action.
    $expected=if($script:importStage -ceq 'choose-source' -and $caption -ceq 'Select standalone lab JSON'){$source}
        elseif($script:importStage -ceq 'choose-malformed' -and $caption -ceq 'Select standalone lab JSON'){$bad}
        elseif($script:importStage -ceq 'choose-memory' -and $caption -ceq 'Select standalone memory JSON'){$memorySource}
        else{throw 'Unexpected exact owned modal stage.'}
    if($candidatePath -cne $expected -or [IO.Path]::GetFullPath($candidatePath) -cne $candidatePath -or
       [IO.Path]::GetDirectoryName($candidatePath) -cne $work -or $candidatePath.Length -gt 2048){throw 'Expected exact private fixture leaf.'}
    $directory=Get-Item -LiteralPath $work
    if(!$directory.PSIsContainer -or $directory.FullName -cne $work -or ($directory.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Private fixture directory changed.'}
        $file=Get-Item -LiteralPath $candidatePath
        $expectedHash=switch -CaseSensitive ($script:importStage){'choose-source'{$sourceHash} 'choose-malformed'{$badHash} 'choose-memory'{$memoryHash} default{throw 'Unexpected exact owned input stage.'}}
        if($file.FullName -cne $candidatePath -or $file.PSIsContainer -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0 -or
           (Get-FileHash -LiteralPath $candidatePath -Algorithm SHA256).Hash -cne $expectedHash){throw 'Exact private input fixture changed.'}
}
function Assert-CurrentNativeModal([long]$nativeHwnd){
    Assert-GgeUiaProcess $script:process $manager.FullName
    $observation=Observe-Modal
    if($observation.Dialogs.Count -ne 1 -or $observation.Dialogs[0].ToInt64() -ne $nativeHwnd -or
       !(Test-DiagnosticModal $nativeHwnd) -or $null -eq (Read-RetainedRoot $nativeHwnd) -or !(Test-DiagnosticModal $nativeHwnd)){
        throw 'Exact current retained native dialog root/owner changed.'
    }
    Assert-GgeUiaProcess $script:process $manager.FullName
}
function Dialog-Path([string]$okName,[string]$path){
    Assert-ExpectedFixturePath $okName $path
    $script:modalExpectedButton=$okName;$script:modalProviderShown=$false;$script:retainedModalHwnd=0L
    # GPUI still opens its actual IFileOpenDialog/IFileSaveDialog using
    # existing Manager UIA controls. The hosted provider has no usable
    # semantic child role/name/handle bridge; the actual v3 native identity
    # witness instead proved the exact ComboBoxEx->Combo->Edit, Static
    # filename label/forward tab stop, and default IDOK+expected caption.
    # This equivalent native control route never acts on UIA unnamed controls.
    $dialog=Wait-Receipt {
        $script:modalWaitProbe=[pscustomobject]@{Eligible=$false;RootMatched=$false;Buttons=-1;Edits=-1;NativeFirstComplete=$false;NativeSecondComplete=$false;NativeFirstPositive=0;NativeSecondPositive=0;NativeFirstButton=$false;NativeSecondButton=$false;NativeStable=$false}
        $observation=Observe-Modal
        if($observation.Dialogs.Count -ne 1){return}
        $modalHwnd=$observation.Dialogs[0].ToInt64()
        if(![GgeOwnedLabDialog]::IsOwnedFileDialog([IntPtr]$modalHwnd,[IntPtr]$script:hwnd)){return}
        if($script:retainedModalHwnd -ne 0 -and $script:retainedModalHwnd -ne $modalHwnd){throw 'Retained exact native modal replaced.'}
        $script:retainedModalHwnd=$modalHwnd
        $script:modalWaitProbe.Eligible=$true
        $modalRoot=Read-RetainedRoot $modalHwnd
        if($null -eq $modalRoot -or !(Test-DiagnosticModal $modalHwnd)){return}
        $script:modalWaitProbe.RootMatched=$true
        Assert-GgeUiaProcess $script:process $manager.FullName
        $native=[GgeOwnedLabModalControls]::Qualify([IntPtr]$modalHwnd,[IntPtr]$script:hwnd,[uint32]$script:process.Id,$okName)
        Assert-GgeUiaProcess $script:process $manager.FullName
        $script:modalWaitProbe.NativeFirstComplete=$native.FirstComplete;$script:modalWaitProbe.NativeSecondComplete=$native.SecondComplete
        $script:modalWaitProbe.NativeFirstPositive=$native.FirstPositive;$script:modalWaitProbe.NativeSecondPositive=$native.SecondPositive
        $script:modalWaitProbe.NativeFirstButton=$native.FirstButton;$script:modalWaitProbe.NativeSecondButton=$native.SecondButton;$script:modalWaitProbe.NativeStable=$native.Stable
        if($native.FirstPositive -gt 1 -or $native.SecondPositive -gt 1){throw 'Ambiguous positively labelled native filename controls.'}
        if($null -ne $native.Bound){
            Assert-CurrentNativeModal $modalHwnd
            if($script:importStage -ceq 'choose-malformed'){
                # Refused was the preceding collision receipt too. Prove a
                # fresh actual ChoosingImport render while the exact owned
                # malformed-input modal is open, before its one native action.
                $currentDoc=Read-Document;if($null -eq $currentDoc){return}
                $currentStatus=Find-Id $currentDoc 'imported-lab-status'
                if($null -eq $currentStatus -or $currentStatus.Current.ProcessId -ne $script:process.Id -or $currentStatus.Current.Name -cne 'Choose standalone JSON report.' -or
                   $null -ne (Find-Id $currentDoc 'imported-lab-source') -or $null -ne (Find-Id $currentDoc 'stale-action')){return}
                foreach($controlId in @('imported-lab-copy','imported-lab-copy-csv','imported-lab-save','imported-lab-save-documents','imported-lab-save-csv-documents')){
                    $controlNode=Find-Id $currentDoc $controlId
                    if($null -eq $controlNode -or $controlNode.Current.ProcessId -ne $script:process.Id -or $controlNode.Current.IsEnabled){return}
                }
                $retiredNode=Find-Id $currentDoc 'imported-lab-export-name'
                if($null -eq $retiredNode -or $retiredNode.Current.ProcessId -ne $script:process.Id -or $retiredNode.Current.ControlType -ne [Windows.Automation.ControlType]::Edit){return}
                $retiredPattern=$retiredNode.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern)
                if(!$retiredPattern.Current.IsReadOnly -or $retiredPattern.Current.Value -cne ''){return}
            }
            if($script:importStage -ceq 'choose-memory'){
                $currentDoc=Read-Document;if($null -eq $currentDoc){return}
                $currentStatus=Find-Id $currentDoc 'imported-memory-status'
                if($null -eq $currentStatus -or $currentStatus.Current.ProcessId -ne $script:process.Id -or $currentStatus.Current.Name -cne 'Choose standalone memory JSON.' -or
                   $null -ne (Find-Id $currentDoc 'imported-memory-source') -or $null -ne (Find-Id $currentDoc 'stale-action')){return}
            }
            Assert-CurrentNativeModal $modalHwnd
            return [pscustomobject]@{Hwnd=$modalHwnd;Bound=$native.Bound}
        }
    } 'native file dialog exact positive controls' 30 'native control'
    Show-ModalObservation (Observe-Modal)
    Write-Host "NATIVE_IMPORT_DIALOG stage=$script:importStage ownerRootExact=True filenamePositiveTwice=True affirmativePositiveTwice=True"
    Assert-ExpectedFixturePath $okName $path
    Assert-CurrentNativeModal $dialog.Hwnd
    if(![GgeOwnedLabModalControls]::SetExactPath($dialog.Bound,$path)){throw 'Exact owned native filename entry or ordinal readback refused; no retry.'}
    Assert-CurrentNativeModal $dialog.Hwnd
    Write-Host "NATIVE_IMPORT_DIALOG stage=$script:importStage exactPrivatePathReadback=True"
    Assert-ExpectedFixturePath $okName $path
    Assert-CurrentNativeModal $dialog.Hwnd
    if(![GgeOwnedLabModalControls]::ClickExactPath($dialog.Bound,$path)){throw 'Exact owned native affirmative action refused or uncertain; no retry.'}
    # The affirmative can close its own modal. Keep exact process/main lease,
    # refuse any different modal, then require all original actual UIA/data
    # receipts; message transport alone cannot count as import/export success.
    Assert-GgeUiaProcess $script:process $manager.FullName
    $after=Observe-Modal
    if($after.Dialogs.Count -eq 1 -and $after.Dialogs[0].ToInt64() -ne $dialog.Hwnd){throw 'Unexpected modal after exact native affirmative.'}
    if($null -eq (Read-RetainedRoot $script:hwnd)){throw 'Retained Manager root changed during native dialog action.'}
    Write-Host "NATIVE_IMPORT_DIALOG stage=$script:importStage exactNativeAffirmativeOnce=True"
    $script:modalExpectedButton=$null;$script:modalWaitProbe=$null;$script:retainedModalHwnd=0L
}

try{
    $startupLog=New-GgeUiaStartupLog $work
    $script:process=Start-Process -FilePath $manager.FullName -PassThru -WindowStyle Normal -RedirectStandardError $startupLog.Stderr
    Assert-GgeUiaProcess $script:process $manager.FullName
    $script:importStage='initial-main-discovery'
    [void](Control 'engine-status' 'Движок не подключён')
    $script:importStage='main-offline-controls'
    Invoke-Button 'language' 'Switch to English';$script:english=$true
    [void](Control 'engine-status' 'Engine disconnected')
    Invoke-Button 'advanced-toggle' 'Advanced diagnostics'
    if((Control 'imported-lab-copy').Current.IsEnabled -or (Control 'imported-lab-copy-csv').Current.IsEnabled -or (Control 'imported-lab-save').Current.IsEnabled -or (Control 'imported-lab-save-documents').Current.IsEnabled -or (Control 'imported-lab-save-csv-documents').Current.IsEnabled){throw 'No export before explicit import.'}
    $script:importStage='choose-source'
    Invoke-Button 'imported-lab-open' 'Open standalone lab report'
    Dialog-Path 'Select standalone lab JSON' $source
    $script:importStage='source-receipt'
    [void](Control 'imported-lab-status' 'Imported report structure checked. Source unauthenticated.')
    [void](Control 'imported-lab-source' 'Unauthenticated source: WARP (software adapter) · D3D11 FL 11_0')
    [void](Control 'imported-lab-graph-source' 'Unauthenticated source · WARP (software adapter)')
    $graphMax=[Numerics.BigInteger]::Zero
    foreach($r in $rows){if($r.outcome.status -ceq 'interval'){$v=[Numerics.BigInteger]::Parse($r.outcome.elapsed_ns);if($v -gt $graphMax){$graphMax=$v}}}
    [void](Control 'imported-lab-graph-scale' "G01 · Pass 0 · Lab frames 0..3 · Reported elapsed scale 0..$graphMax ns")
    if((Control 'imported-lab-graph-effect-G01' 'Effect G01 (selected)').Current.IsEnabled -or (Control 'imported-lab-graph-pass-0' 'Pass 0 (selected)').Current.IsEnabled){throw 'Expected exact selected reported series, no redundant action.'}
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
        $mark=if($o.status -ceq 'interval'){'Point'}else{'Gap (no timing)'}
        [void](Control "imported-lab-graph-point-$($r.effect)-$($r.frame_index)-$($r.pass_index)" "$mark · Lab frame $($r.frame_index) · Pass $($r.pass_index) · $detail")
    }
    Set-Clipboard -Value 'GGE_OWNED_IMPORT_CLIPBOARD_SENTINEL'
    Invoke-Button 'imported-lab-copy-csv' 'Copy reported timing CSV'
    [void](Wait-Receipt {
        $doc=Read-Document;if($null -eq $doc){return $null}
        $statusNode=Find-Id $doc 'imported-lab-status'
        $copyNode=Find-Id $doc 'imported-lab-copy'
        if($null -eq $statusNode -or $null -eq $copyNode -or $statusNode.Current.ProcessId -ne $script:process.Id -or $copyNode.Current.ProcessId -ne $script:process.Id -or
           $statusNode.Current.Name -cne 'Reported timing CSV copy requested.' -or !$copyNode.Current.IsEnabled -or
           $null -ne (Find-Id $doc 'stale-action') -or (Get-Clipboard -Raw) -cne $expectedCsv){return $null}
        return $true
    } 'exact standalone reported timing CSV clipboard and fresh JSON copy control')
    $script:importStage='csv-documents-filename'
    if((Control 'imported-lab-save-documents').Current.IsEnabled -or (Control 'imported-lab-save-csv-documents').Current.IsEnabled){throw 'Empty filename must refuse both writes.'}
    $csvEditor=Control 'imported-lab-export-name' 'New JSON or CSV filename in Documents'
    if($csvEditor.Current.ControlType -ne [Windows.Automation.ControlType]::Edit){throw 'Expected actual accessible CSV filename editor.'}
    $csvValue=$csvEditor.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern)
    if($csvValue.Current.IsReadOnly -or $csvValue.Current.Value -cne ''){throw 'Expected fresh empty CSV filename.'}
    Assert-Current $csvEditor $script:hwnd
    $csvValue.SetValue($csvLeaf)
    Assert-DocumentsFixture
    if(Test-Path -LiteralPath $csvSaved){throw 'Expected absent unique CSV leaf.'}
    Invoke-DocumentsSave 'Reported timing CSV copy requested.' $true
    $script:importStage='csv-export-receipt'
    [void](Control 'imported-lab-status' 'New CSV file saved and verified.')
    if([IO.File]::ReadAllText($csvSaved) -cne $expectedCsv){throw 'Explicit new CSV differs from exact checked reported rows.'}
    Assert-DocumentsFixture
    $csvReceipt=[GgeOwnedDocumentsExport]::Observe($documents,$documentsId,$csvLeaf,[uint64]$csvLength,$csvHash)
    if($null -eq $csvReceipt -or $csvReceipt.Hash -cne $csvHash){throw 'Actual new exact CSV native identity/links/streams/hash proof unavailable.'}
    # Restore the empty bound editor for the existing JSON route, not a second write.
    $csvEditor=Wait-Receipt {
        $doc=Read-Document;if($null -eq $doc){return $null}
        $statusNode=Find-Id $doc 'imported-lab-status';$editor=Find-Id $doc 'imported-lab-export-name'
        if($null -eq $statusNode -or $null -eq $editor -or $statusNode.Current.ProcessId -ne $script:process.Id -or $editor.Current.ProcessId -ne $script:process.Id -or $statusNode.Current.Name -cne 'New CSV file saved and verified.' -or !$editor.Current.IsEnabled -or $editor.Current.ControlType -ne [Windows.Automation.ControlType]::Edit){return $null}
        $value=$editor.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern)
        if($value.Current.IsReadOnly -or $value.Current.Value -cne $csvLeaf){return $null}
        return $editor
    } 'settled exact CSV filename editor'
    Assert-Current $csvEditor $script:hwnd
    $csvEditor.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).SetValue('')
    [void](Wait-Receipt {
        $doc=Read-Document;if($null -eq $doc){return $null}
        $editor=Find-Id $doc 'imported-lab-export-name';$nameStatus=Find-Id $doc 'imported-lab-export-name-status';$copyNode=Find-Id $doc 'imported-lab-copy'
        if($null -eq $editor -or $null -eq $nameStatus -or $null -eq $copyNode -or $editor.Current.ProcessId -ne $script:process.Id -or $nameStatus.Current.ProcessId -ne $script:process.Id -or $copyNode.Current.ProcessId -ne $script:process.Id -or !$copyNode.Current.IsEnabled -or $nameStatus.Current.Name -cne 'Enter a valid new JSON or CSV filename.' -or $null -ne (Find-Id $doc 'stale-action')){return $null}
        if($editor.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).Current.Value -cne ''){return $null}
        return $true
    } 'fresh empty filename and JSON copy after CSV publication')
    Invoke-Button 'imported-lab-copy' 'Copy imported JSON'
    $freshSave=Wait-Receipt {
        if((Get-Clipboard -Raw) -cne $text){return $null}
        return (Read-CopyReadySave)
    } 'exact regenerated clipboard bytes and fresh copy-requested Save control'
    $script:importStage='choose-export'
    $currentSave=Read-CopyReadySave
    if($null -eq $currentSave -or ![Windows.Automation.Automation]::Compare($freshSave,$currentSave) -or
       $freshSave.Current.ControlType -ne [Windows.Automation.ControlType]::Button -or
       $freshSave.Current.Name -cne 'Save new imported JSON'){throw 'Exact current rendered Save control changed; no retry.'}
    Assert-Current $freshSave $script:hwnd
    # The old visual chooser is still present and freshly bound; actual
    # export acceptance now exercises the separate application-owned
    # accessible Documents route, not unidentified shell Save controls.
    $script:importStage='documents-filename'
    if((Control 'imported-lab-save-documents').Current.IsEnabled -or (Control 'imported-lab-save-csv-documents').Current.IsEnabled){throw 'Empty filename must not admit a write.'}
    $nameEditor=Control 'imported-lab-export-name' 'New JSON or CSV filename in Documents'
    if($nameEditor.Current.ControlType -ne [Windows.Automation.ControlType]::Edit){throw 'Expected actual accessible filename editor.'}
    $nameValue=$nameEditor.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern)
    if($nameValue.Current.IsReadOnly -or $nameValue.Current.Value -cne ''){throw 'Expected fresh empty editable filename.'}
    Assert-Current $nameEditor $script:hwnd
    $nameValue.SetValue($exportLeaf)
    Assert-DocumentsFixture
    if(Test-Path -LiteralPath $saved){throw 'Expected absent unique Documents leaf before explicit Save.'}
    Invoke-DocumentsSave 'Imported JSON copy requested.'
    $script:importStage='export-receipt'
    [void](Control 'imported-lab-status' 'New file saved and verified.')
    if([IO.File]::ReadAllText($saved) -cne $text){throw 'Explicit new JSON differs from exact checked canonical source.'}
    $savedHash=(Get-FileHash -LiteralPath $saved -Algorithm SHA256).Hash
    $canonicalHash=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($text)))
    if($savedHash -cne $canonicalHash){throw 'Explicit saved bytes are not exact canonical UTF-8.'}
    $canonicalLength=[Text.Encoding]::UTF8.GetByteCount($text)
    Assert-DocumentsFixture
    $exportReceipt=[GgeOwnedDocumentsExport]::Observe($documents,$documentsId,$exportLeaf,[uint64]$canonicalLength,$canonicalHash)
    if($null -eq $exportReceipt -or $exportReceipt.Hash -cne $canonicalHash){throw 'Actual new exact Documents file native identity/links/streams/hash proof unavailable.'}
    # One separate explicit collision request after successful publication.
    # This is not a retry of an uncertain mutation: exact existing bytes and
    # native identity must be refused and preserved by CREATE_NEW.
    $script:importStage='documents-collision'
    Invoke-DocumentsSave 'New file saved and verified.'
    [void](Control 'imported-lab-status' 'Operation refused; source and existing files unchanged.')
    Assert-DocumentsFixture
    $afterCollision=[GgeOwnedDocumentsExport]::Observe($documents,$documentsId,$exportLeaf,[uint64]$canonicalLength,$canonicalHash)
    if($null -eq $afterCollision -or $afterCollision.Id -cne $exportReceipt.Id -or $afterCollision.Hash -cne $canonicalHash){throw 'Existing Documents output changed on explicit collision refusal.'}
    $script:importStage='choose-malformed'
    Invoke-Button 'imported-lab-open' 'Open standalone lab report'
    Dialog-Path 'Select standalone lab JSON' $bad
    $script:importStage='malformed-receipt'
    [void](Control 'imported-lab-status' 'Operation refused; source and existing files unchanged.')
    if((Control 'imported-lab-copy').Current.IsEnabled -or (Control 'imported-lab-copy-csv').Current.IsEnabled -or (Control 'imported-lab-save').Current.IsEnabled -or (Control 'imported-lab-save-documents').Current.IsEnabled -or (Control 'imported-lab-save-csv-documents').Current.IsEnabled -or $null -ne (Find-Id (Read-Document) 'imported-lab-source') -or $null -ne (Find-Id (Read-Document) 'imported-lab-graph')){throw 'Rejected replacement retained an actionable prior report.'}
    if((Get-Clipboard -Raw) -cne $text){throw 'Invalid import wrote clipboard.'}
    $retiredEditor=Control 'imported-lab-export-name' 'New JSON or CSV filename in Documents'
    if($retiredEditor.Current.ControlType -ne [Windows.Automation.ControlType]::Edit){throw 'Retired filename editor role changed.'}
    $retiredValue=$retiredEditor.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern)
    if($retiredValue.Current.Value -cne '' -or !$retiredValue.Current.IsReadOnly){throw 'Failed replacement retained an actionable filename.'}
    Assert-DocumentsFixture
    $afterMalformed=[GgeOwnedDocumentsExport]::Observe($documents,$documentsId,$exportLeaf,[uint64]$canonicalLength,$canonicalHash)
    if($null -eq $afterMalformed -or $afterMalformed.Id -cne $exportReceipt.Id){throw 'Malformed replacement changed exact native output identity.'}
    $afterCsv=[GgeOwnedDocumentsExport]::Observe($documents,$documentsId,$csvLeaf,[uint64]$csvLength,$csvHash)
    if($null -eq $afterCsv -or $afterCsv.Id -cne $csvReceipt.Id){throw 'Later operations changed exact CSV output identity or bytes.'}
    # Separate actual WARP memory report. A valid memory import must not
    # fabricate a budget, revive the malformed timeline or write clipboard.
    [void](Control 'imported-memory-status' 'No memory report selected.')
    $script:importStage='choose-memory'
    Invoke-Button 'imported-memory-open' 'Open standalone memory budget report'
    Dialog-Path 'Select standalone memory JSON' $memorySource
    $script:importStage='memory-receipt'
    [void](Control 'imported-memory-status' 'Memory report structure checked. Source unauthenticated.')
    [void](Control 'imported-memory-source' 'Unauthenticated source · Requested driver: WARP · Observed adapter: software (reported)')
    [void](Control 'imported-memory-unavailable' 'Software adapter (WARP); no numeric memory observation.')
    $doc=Read-Document
    if($null -eq $doc -or $null -ne (Find-Id $doc 'imported-memory-local') -or $null -ne (Find-Id $doc 'imported-memory-non-local') -or
       $null -ne (Find-Id $doc 'imported-lab-source') -or (Get-Clipboard -Raw) -cne $text){throw 'Memory import fabricated numeric rows, revived timeline or changed clipboard.'}
    if(Test-Path -LiteralPath $profile){throw 'Read-only lab fixture created a profile store.'}
    if((Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash -cne $sourceHash -or (Get-FileHash -LiteralPath $bad -Algorithm SHA256).Hash -cne $badHash -or
       (Get-FileHash -LiteralPath $memorySource -Algorithm SHA256).Hash -cne $memoryHash -or (Get-FileHash -LiteralPath $saved -Algorithm SHA256).Hash -cne $savedHash -or (Get-FileHash -LiteralPath $csvSaved -Algorithm SHA256).Hash -cne $csvHash -or (Get-FileHash -LiteralPath $manager.FullName -Algorithm SHA256).Hash -cne $managerHash -or
       (Get-FileHash -LiteralPath $recorder.FullName -Algorithm SHA256).Hash -cne $recorderHash){throw 'Fixture inputs/export or actual build artifacts changed.'}
    $ok=$true
    Write-Output 'PASS actual standalone WARP source, exact owned native Open import, all 11 summary+4 raw UIA row controls, explicit copy and accessible Documents new-file Save, no-overwrite collision/malformed refusal and separate actual WARP nonnumeric memory import, no runtime/game authority.'
} catch {
    Show-ImportDiagnostic
    throw
} finally {
    try{if($null -ne $script:process){Stop-GgeUiaProcess $script:process $manager.FullName}}catch{if($ok){throw};Write-Warning 'Owned process cleanup failed; fixture preserved.'}
    try{Set-Clipboard -Value $(if($null -eq $clipBefore){''}else{$clipBefore})}catch{if($ok){throw};Write-Warning 'Clipboard restoration failed.'}
    if($null -ne $startupLog){if(!$ok){Show-GgeUiaStartupLog $startupLog}else{Remove-GgeUiaStartupLog $startupLog}}
    if($ok){
        # Verify the exact private inputs as before. Remove only the uniquely
        # created own Documents output through its exact held identity/hash,
        # single-link/no-ADS proof (never a path-based broad cleanup).
        $expected=@{'standalone.json'=$sourceHash;'malformed.json'=$badHash;'standalone-memory.json'=$memoryHash}
        $items=@(Get-ChildItem -LiteralPath $work -Force)
        if($items.Count -ne 3){throw 'Unexpected import fixture residue; preserve.'}
        foreach($item in $items){
            if(!$expected.ContainsKey($item.Name) -or $item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0 -or
               (Get-FileHash -LiteralPath $item.FullName -Algorithm SHA256).Hash -cne $expected[$item.Name]){throw 'Unexpected import fixture evidence; preserve.'}
            if(@(Get-Item -LiteralPath $item.FullName -Stream * | Where-Object Stream -CNE ':$DATA').Count -ne 0){throw 'Unexpected import fixture stream; preserve.'}
        }
        Assert-DocumentsFixture
        if($null -eq $exportReceipt -or ![GgeOwnedDocumentsExport]::DeleteExact($documents,$documentsId,$exportLeaf,[uint64]$canonicalLength,$canonicalHash,$exportReceipt.Id) -or (Test-Path -LiteralPath $saved)){
            throw 'Exact own Documents output cleanup failed; no broad deletion.'
        }
        if($null -eq $csvReceipt -or ![GgeOwnedDocumentsExport]::DeleteExact($documents,$documentsId,$csvLeaf,[uint64]$csvLength,$csvHash,$csvReceipt.Id) -or (Test-Path -LiteralPath $csvSaved)){
            throw 'Exact own CSV Documents output cleanup failed; no broad deletion.'
        }
        if(Test-Path -LiteralPath $profile){throw 'Profile unexpectedly created after close.'}
        Write-Host 'PASS exact own Documents output native identity/hash cleanup and profile absence.'
    }
}
