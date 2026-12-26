# Isolated hosted Save dialog identity diagnostic, NOT acceptance. Reuses
# the actually proven source-import/row/clipboard/Save-dispatch prefix.
# The Save modal is observed only: no filename value or affirmative action.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$ManagerExe,[Parameter(Mandatory)][string]$RecorderExe)
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
if(!$IsWindows -or $env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:GITHUB_REF -cne 'refs/heads/gge-diagnostic/owned-lab-save-modal'){throw 'Isolated hosted Windows Save identity diagnostic only.'}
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
    static bool ExpectedButtonCaption(string expected,string caption) {
        if(expected=="Select standalone lab JSON")return String.Equals(expected,caption,StringComparison.Ordinal);
        // Win32 mnemonic marker does not change the Save command's caption.
        return expected=="Save"&&(caption=="Save"||caption=="&Save");
    }
    static bool ValidExpected(string expected) {return expected=="Select standalone lab JSON"||expected=="Save";}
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
        // Caller separately admits ONLY the three exact hosted private
        // paths and checks source hashes/export absence. This bounds the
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
        if(bound==null||bound.Expected!="Select standalone lab JSON"||!ValidFixtureText(path)||!Requalify(bound)||!CurrentFilename(bound))return false;
        UIntPtr result;
        // Exactly one WM_SETTEXT on the independently verified native Edit.
        // System message (<WM_USER) has documented cross-process string marshalling.
        if(SetTextMessage(bound.Filename.Edit,0x000c,UIntPtr.Zero,path,QueryFlags,1000,out result)==IntPtr.Zero||result.ToUInt64()!=1)return false;
        return Requalify(bound)&&ReadExactPath(bound,path);
    }
    public static bool ClickExactPath(Binding bound,string path) {
        if(bound==null||bound.Expected!="Select standalone lab JSON"||!ValidFixtureText(path)||!Requalify(bound)||!ReadExactPath(bound,path)||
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
    // Save-only independent read-only diagnostic. No value reads/actions.
    // All caption data is compared in-process against exact closed literals.
    static string ClosedCaption(string caption) {
        if(FilenameCaption(caption))return "filename";
        switch(caption) {
            case "File name: ": case "File &name: ": case "&File name: ": return "filename-trailing-space";
            case "File &name": case "&File name": return "filename";
            case "Name:": case "Name": case "&Name:": case "&Name": return "generic-name-not-authority";
            case "Save as type:": case "Save as type": case "Save as &type:": case "Save as &type": return "file-type-not-authority";
            case "Folder:": case "Folder": case "&Folder:": case "&Folder": return "folder-not-authority";
            case null:return "unavailable";
            default:return "other-omitted";
        }
    }
    public sealed class SaveField {
        public NativeEditObservation Prior {get;internal set;}
        public ChildObservation Edit {get;internal set;} public ChildObservation Inner {get;internal set;} public ChildObservation Outer {get;internal set;}
        public ChildObservation Target {get;internal set;} public ChildObservation Label {get;internal set;} public ChildObservation Forward {get;internal set;}
        internal IntPtr EditHwnd,InnerHwnd,OuterHwnd,TargetHwnd,LabelHwnd,ForwardHwnd,ParentHwnd;
        public bool StyleKnown {get;internal set;} public bool ReadOnly {get;internal set;} public bool Password {get;internal set;} public bool Multiline {get;internal set;}
        public bool ActiveEdit {get;internal set;} public bool InfoQuery {get;internal set;} public bool InfoComboPresent {get;internal set;} public bool InfoItemPresent {get;internal set;}
        public bool InfoComboExact {get;internal set;} public bool InfoItemExact {get;internal set;}
        public bool OuterComboQuery {get;internal set;} public bool OuterEditQuery {get;internal set;} public bool OuterComboExact {get;internal set;} public bool OuterEditExact {get;internal set;}
        public bool DirectEditParent {get;internal set;} public bool DirectInnerParent {get;internal set;} public bool ShapeExact {get;internal set;}
        public bool TargetTabStop {get;internal set;} public bool StaticLabelExact {get;internal set;} public bool ForwardTabStop {get;internal set;} public bool ForwardTargetExact {get;internal set;}
        public bool ForwardToTarget {get;internal set;} public bool ForwardToInner {get;internal set;} public bool ForwardToEdit {get;internal set;}
        public string Shape {get;internal set;} public string LabelSearch {get;internal set;} public string CaptionKind {get;internal set;}
        public bool Positive {get;internal set;}
    }
    static SaveField ObserveSaveField(NativeEditObservation old,IntPtr modal,IntPtr owner,uint pid) {
        var r=new SaveField{Prior=old,EditHwnd=old.Edit,Shape="unproved",LabelSearch="not-admitted",CaptionKind="unavailable"};
        r.Edit=Child(old.Edit,modal,owner,pid);
        r.Inner=Child(IntPtr.Zero,modal,owner,pid);r.Outer=Child(IntPtr.Zero,modal,owner,pid);
        r.Target=Child(IntPtr.Zero,modal,owner,pid);r.Label=Child(IntPtr.Zero,modal,owner,pid);r.Forward=Child(IntPtr.Zero,modal,owner,pid);
        uint style=0;
        r.StyleKnown=r.Edit.Exact&&Style(old.Edit,out style);
        if(r.StyleKnown){r.ReadOnly=(style&EditReadOnly)!=0;r.Password=(style&EditPassword)!=0;r.Multiline=(style&EditMultiline)!=0;}
        r.ActiveEdit=ActiveChild(old.Edit,modal,owner,pid,"edit")&&r.StyleKnown&&Style(old.Edit,out style)&&(style&(EditReadOnly|EditPassword|EditMultiline))==0;
        if(!r.ActiveEdit) return r;
        var edit=old.Edit;var parent=GetParent(edit);r.ParentHwnd=parent;
        var inner=IntPtr.Zero;var outer=IntPtr.Zero;var target=IntPtr.Zero;
        if(parent==modal){r.Shape="direct-dialog-edit";r.DirectEditParent=true;r.ShapeExact=true;target=edit;}
        else if(ActiveChild(parent,modal,owner,pid,"combo")){
            inner=parent;r.DirectEditParent=GetParent(edit)==inner;
            var candidateOuter=GetParent(inner);
            if(ActiveChild(candidateOuter,modal,owner,pid,"comboex")){outer=candidateOuter;r.Shape="comboex-nested-edit";}
            else {r.Shape="ordinary-combo-edit";target=inner;}
        }else if(ActiveChild(parent,modal,owner,pid,"comboex")){
            outer=parent;r.Shape="comboex-direct-edit";r.DirectEditParent=GetParent(edit)==outer;
        }else{return r;}
        // Observe actual positive CBEM HWND relationships in both possible
        // direct native parent forms, not ID/orientation guesses. Only query
        // the positively retained current own modal's actual ComboBoxEx.
        if(outer!=IntPtr.Zero){
            r.Outer=Child(outer,modal,owner,pid);r.OuterHwnd=outer;
            UIntPtr comboResult,editResult;
            if(!ActiveChild(outer,modal,owner,pid,"comboex"))return r;
            r.OuterComboQuery=QueryMessage(outer,0x406,UIntPtr.Zero,IntPtr.Zero,QueryFlags,500,out comboResult)!=IntPtr.Zero;
            var returnedCombo=r.OuterComboQuery?new IntPtr(unchecked((long)comboResult.ToUInt64())):IntPtr.Zero;
            if(inner==IntPtr.Zero&&ActiveChild(returnedCombo,modal,owner,pid,"combo")&&GetParent(returnedCombo)==outer)inner=returnedCombo;
            r.OuterComboExact=r.OuterComboQuery&&inner!=IntPtr.Zero&&returnedCombo==inner&&ActiveChild(inner,modal,owner,pid,"combo")&&GetParent(inner)==outer;
            if(!ActiveChild(outer,modal,owner,pid,"comboex")||GetParent(edit)!=parent)return r;
            r.OuterEditQuery=QueryMessage(outer,0x407,UIntPtr.Zero,IntPtr.Zero,QueryFlags,500,out editResult)!=IntPtr.Zero;
            r.OuterEditExact=r.OuterEditQuery&&editResult.ToUInt64()==unchecked((ulong)edit.ToInt64())&&ActiveChild(edit,modal,owner,pid,"edit")&&GetParent(edit)==parent;
            r.DirectInnerParent=inner!=IntPtr.Zero&&GetParent(inner)==outer;
            r.ShapeExact=r.OuterComboExact&&r.OuterEditExact&&r.DirectInnerParent&&r.DirectEditParent&&
                ActiveChild(outer,modal,owner,pid,"comboex")&&((parent==inner&&GetParent(edit)==inner)||(parent==outer&&GetParent(edit)==outer));
            target=outer;
        }
        if(inner!=IntPtr.Zero){
            r.Inner=Child(inner,modal,owner,pid);r.InnerHwnd=inner;
            if(ActiveChild(inner,modal,owner,pid,"combo")){
                var info=new ComboInfo{Size=(uint)Marshal.SizeOf<ComboInfo>()};
                r.InfoQuery=GetComboBoxInfo(inner,ref info);
                r.InfoComboPresent=r.InfoQuery&&info.Combo!=IntPtr.Zero;r.InfoItemPresent=r.InfoQuery&&info.Item!=IntPtr.Zero;
                r.InfoComboExact=r.InfoQuery&&info.Combo==inner;r.InfoItemExact=r.InfoQuery&&info.Item==edit;
                if(outer==IntPtr.Zero)r.ShapeExact=r.InfoComboExact&&r.InfoItemExact&&r.DirectEditParent&&GetParent(edit)==inner&&ActiveChild(edit,modal,owner,pid,"edit");
            }
        }
        r.TargetHwnd=target;r.Target=Child(target,modal,owner,pid);
        r.TargetTabStop=r.Target.Exact&&Style(target,out style)&&(style&TabStop)!=0;
        // Label diagnostic is read-only even when shape fails. Never call it
        // action authority. Keep exact active native target/parent and stop
        // on the first preceding Static or WS_GROUP|WS_TABSTOP boundary.
        if(!r.Target.Exact||!r.Target.Visible||!r.Target.Enabled){r.LabelSearch="target-inactive";return r;}
        var labelParent=GetParent(target);
        if(labelParent!=modal&&!Depth(labelParent,modal,owner,pid)){r.LabelSearch="parent-unproved";return r;}
        var sibling=target;var seen=new HashSet<IntPtr>{target};
        for(int i=0;i<128;i++){
            sibling=GetWindow(sibling,3);
            if(sibling==IntPtr.Zero||!seen.Add(sibling)||!Depth(sibling,modal,owner,pid)||GetParent(sibling)!=labelParent){r.LabelSearch="sibling-end-or-changed";return r;}
            if(Kind(sibling)=="static"){
                r.LabelSearch="static";r.LabelHwnd=sibling;r.Label=Child(sibling,modal,owner,pid);
                r.StaticLabelExact=r.Label.Exact&&r.Label.Visible&&GetParent(sibling)==labelParent;
                if(!r.StaticLabelExact)return r;
                r.CaptionKind=ClosedCaption(Caption(sibling,modal,owner,pid,"static"));
                var next=GetNextDlgTabItem(labelParent,sibling,false);r.ForwardHwnd=next;r.Forward=Child(next,modal,owner,pid);
                r.ForwardToTarget=next==target;r.ForwardToInner=inner!=IntPtr.Zero&&next==inner;r.ForwardToEdit=next==edit;
                r.ForwardTabStop=r.Forward.Exact&&r.Forward.Visible&&r.Forward.Enabled&&Depth(next,modal,owner,pid)&&Style(next,out style)&&(style&TabStop)!=0;
                r.ForwardTargetExact=r.ForwardTabStop&&(r.ForwardToTarget||(r.ShapeExact&&(r.ForwardToInner||r.ForwardToEdit)));
                r.Positive=r.ShapeExact&&r.StaticLabelExact&&(r.CaptionKind=="filename"||r.CaptionKind=="filename-trailing-space")&&r.ForwardTargetExact&&
                    ActiveChild(edit,modal,owner,pid,"edit")&&GetParent(edit)==parent&&Style(edit,out style)&&(style&(EditReadOnly|EditPassword|EditMultiline))==0&&
                    Depth(target,modal,owner,pid)&&Depth(sibling,modal,owner,pid)&&GetParent(target)==labelParent&&GetParent(sibling)==labelParent&&
                    GetNextDlgTabItem(labelParent,sibling,false)==next&&IsWindowVisible(next)&&IsWindowEnabled(next)&&Style(next,out style)&&(style&TabStop)!=0&&
                    ClosedCaption(Caption(sibling,modal,owner,pid,"static"))==r.CaptionKind;
                return r;
            }
            uint siblingStyle;if(!Style(sibling,out siblingStyle)||(siblingStyle&(Group|TabStop))==(Group|TabStop)){r.LabelSearch="group-or-unproved-style";return r;}
        }
        r.LabelSearch="bounded-stop";return r;
    }
    static bool SameSaveField(SaveField a,SaveField b) {
        return a.Positive&&b.Positive&&a.Shape==b.Shape&&a.CaptionKind==b.CaptionKind&&a.EditHwnd==b.EditHwnd&&a.ParentHwnd==b.ParentHwnd&&
            a.InnerHwnd==b.InnerHwnd&&a.OuterHwnd==b.OuterHwnd&&a.TargetHwnd==b.TargetHwnd&&a.LabelHwnd==b.LabelHwnd&&a.ForwardHwnd==b.ForwardHwnd&&
            a.Edit.Id==b.Edit.Id&&a.Edit.ParentId==b.Edit.ParentId&&a.Inner.Id==b.Inner.Id&&a.Outer.Id==b.Outer.Id&&a.Target.Id==b.Target.Id&&a.Label.Id==b.Label.Id&&a.Forward.Id==b.Forward.Id;
    }
    public sealed class SaveScan {
        public NativeFilenameObservation Native {get;internal set;} public SaveField[] Fields {get;internal set;} public SaveField[] Positive {get;internal set;} public bool Complete {get;internal set;}
    }
    static SaveScan ScanSave(IntPtr modal,IntPtr owner,uint pid) {
        var r=new SaveScan();r.Native=ObserveFilename(modal,owner,pid);var fields=new List<SaveField>();var positive=new List<SaveField>();
        r.Complete=r.Native.Complete&&UniqueModal(modal,owner,pid);
        if(r.Complete)foreach(var old in r.Native.Edits){
            if(!UniqueModal(modal,owner,pid)||!Depth(old.Edit,modal,owner,pid)){r.Complete=false;break;}
            var field=ObserveSaveField(old,modal,owner,pid);fields.Add(field);if(field.Positive)positive.Add(field);
        }
        r.Complete=r.Complete&&UniqueModal(modal,owner,pid);r.Fields=fields.ToArray();r.Positive=positive.ToArray();return r;
    }
    public sealed class SaveWitness {
        public SaveScan First {get;internal set;} public SaveScan Second {get;internal set;} public bool FirstAffirmative {get;internal set;} public bool SecondAffirmative {get;internal set;}
        public bool SameAffirmative {get;internal set;} public bool SameFilename {get;internal set;} public bool SameEditInventory {get;internal set;} public bool Positive {get;internal set;}
    }
    public static SaveWitness ObserveSave(IntPtr modal,IntPtr owner,uint pid) {
        var r=new SaveWitness();if(!UniqueModal(modal,owner,pid))return r;
        var before=PositiveButton(modal,owner,pid,"Save");r.FirstAffirmative=before!=IntPtr.Zero;
        r.First=ScanSave(modal,owner,pid);r.Second=ScanSave(modal,owner,pid);
        var after=PositiveButton(modal,owner,pid,"Save");r.SecondAffirmative=after!=IntPtr.Zero;r.SameAffirmative=r.FirstAffirmative&&r.SecondAffirmative&&before==after;
        r.SameEditInventory=r.First.Complete&&r.Second.Complete&&r.First.Fields.Length==r.Second.Fields.Length;
        if(r.SameEditInventory)foreach(var first in r.First.Fields){
            int matches=0;foreach(var second in r.Second.Fields)if(first.EditHwnd==second.EditHwnd&&first.Edit.Id==second.Edit.Id&&first.Edit.ParentId==second.Edit.ParentId&&first.ParentHwnd==second.ParentHwnd)++matches;
            if(matches!=1){r.SameEditInventory=false;break;}
        }
        r.SameFilename=r.First.Complete&&r.Second.Complete&&r.First.Positive.Length==1&&r.Second.Positive.Length==1&&SameSaveField(r.First.Positive[0],r.Second.Positive[0]);
        r.Positive=r.SameEditInventory&&r.SameFilename&&r.SameAffirmative&&UniqueModal(modal,owner,pid);return r;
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
function Assert-ExpectedFixturePath([string]$caption,[string]$candidatePath){
    # This hosted fixture can name exactly these three private leaves, never
    # a caller-selected arbitrary destination or an existing export.
    $expected=if($script:importStage -ceq 'choose-source' -and $caption -ceq 'Select standalone lab JSON'){$source}
        elseif($script:importStage -ceq 'choose-export' -and $caption -ceq 'Save'){$saved}
        elseif($script:importStage -ceq 'choose-malformed' -and $caption -ceq 'Select standalone lab JSON'){$bad}
        else{throw 'Unexpected exact owned modal stage.'}
    if($candidatePath -cne $expected -or [IO.Path]::GetFullPath($candidatePath) -cne $candidatePath -or
       [IO.Path]::GetDirectoryName($candidatePath) -cne $work -or $candidatePath.Length -gt 2048){throw 'Expected exact private fixture leaf.'}
    $directory=Get-Item -LiteralPath $work
    if(!$directory.PSIsContainer -or $directory.FullName -cne $work -or ($directory.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Private fixture directory changed.'}
    if($script:importStage -ceq 'choose-export'){
        if(Test-Path -LiteralPath $candidatePath){throw 'Expected absent new export leaf; refusing overwrite.'}
    }else{
        $file=Get-Item -LiteralPath $candidatePath
        $expectedHash=if($script:importStage -ceq 'choose-source'){$sourceHash}else{$badHash}
        if($file.FullName -cne $candidatePath -or $file.PSIsContainer -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0 -or
           (Get-FileHash -LiteralPath $candidatePath -Algorithm SHA256).Hash -cne $expectedHash){throw 'Exact private input fixture changed.'}
    }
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
    if($script:importStage -cne 'choose-source' -or $okName -cne 'Select standalone lab JSON'){throw 'Diagnostic may act only on the already proven private source dialog.'}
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
        if($null -ne $native.Bound){Assert-CurrentNativeModal $modalHwnd;return [pscustomobject]@{Hwnd=$modalHwnd;Bound=$native.Bound}}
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
    if((Control 'imported-lab-copy').Current.IsEnabled -or (Control 'imported-lab-save').Current.IsEnabled){throw 'No export before explicit import.'}
    $script:importStage='choose-source'
    Invoke-Button 'imported-lab-open' 'Open standalone lab report'
    Dialog-Path 'Select standalone lab JSON' $source
    $script:importStage='source-receipt'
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
    $freshSave.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
    # STOP before the Save field value or any modal action. Exact same
    # retained native modal, actual GPUI ChoosingExport state and no output.
    Assert-ExpectedFixturePath 'Save' $saved
    $script:modalExpectedButton='Save';$script:retainedModalHwnd=0L
    $saveHwnd=Wait-Receipt {
        $doc=Read-Document;if($null -eq $doc){return}
        $statusNode=Find-Id $doc 'imported-lab-status'
        if($null -eq $statusNode -or $statusNode.Current.ProcessId -ne $script:process.Id -or $statusNode.Current.Name -cne 'Choose a new JSON destination.' -or
           $null -ne (Find-Id $doc 'stale-action')){return}
        $modalSeen=Observe-Modal
        if($modalSeen.Dialogs.Count -ne 1){return}
        $candidateHwnd=$modalSeen.Dialogs[0].ToInt64()
        if($null -eq (Read-RetainedRoot $candidateHwnd) -or !(Test-DiagnosticModal $candidateHwnd)){return}
        if($script:retainedModalHwnd -ne 0 -and $script:retainedModalHwnd -ne $candidateHwnd){throw 'Diagnostic retained Save modal changed.'}
        $script:retainedModalHwnd=$candidateHwnd
        return $candidateHwnd
    } 'actual exact owned Save modal and current ChoosingExport state'
    Assert-CurrentNativeModal $saveHwnd
    Show-ModalObservation (Observe-Modal)
    $proof=[GgeOwnedLabModalControls]::ObserveSave([IntPtr]$saveHwnd,[IntPtr]$script:hwnd,[uint32]$script:process.Id)
    Assert-CurrentNativeModal $saveHwnd
    if($null -eq $proof.First -or $null -eq $proof.Second){throw 'Save native diagnostic observation unavailable.'}
    $scanNumber=0
    foreach($scan in @($proof.First,$proof.Second)){
        ++$scanNumber
        Write-Host "SAVE_NATIVE_SCAN scan=$scanNumber complete=$($scan.Complete) visited=$($scan.Native.Visited) visible=$($scan.Native.Visible) edits=$($scan.Native.EditCount) combo=$($scan.Native.ComboCount) comboex=$($scan.Native.ComboExCount) static=$($scan.Native.StaticCount) directui=$($scan.Native.DirectUiCount) oldPositive=$($scan.Native.Positive.Length) diagnosticPositive=$($scan.Positive.Length)"
        foreach($field in $scan.Fields){
            # Exact closed class/path-independent labels, bounded native
            # control IDs, booleans. Never log handles/caption text/values.
            Write-Host "SAVE_NATIVE_EDIT scan=$scanNumber editId=$($field.Edit.Id) exact=$($field.Edit.Exact) direct=$($field.Edit.Direct) visible=$($field.Edit.Visible) enabled=$($field.Edit.Enabled) parentClass=$($field.Edit.ParentClass) parentId=$($field.Edit.ParentId) styleKnown=$($field.StyleKnown) readonly=$($field.ReadOnly) password=$($field.Password) multiline=$($field.Multiline) active=$($field.ActiveEdit) shape=$($field.Shape) shapeExact=$($field.ShapeExact) directEdit=$($field.DirectEditParent) directInner=$($field.DirectInnerParent)"
            Write-Host "SAVE_NATIVE_RELATION scan=$scanNumber editId=$($field.Edit.Id) innerId=$($field.Inner.Id) innerClass=$($field.Inner.Class) innerExact=$($field.Inner.Exact) innerVisible=$($field.Inner.Visible) innerEnabled=$($field.Inner.Enabled) outerId=$($field.Outer.Id) outerClass=$($field.Outer.Class) outerExact=$($field.Outer.Exact) outerVisible=$($field.Outer.Visible) outerEnabled=$($field.Outer.Enabled) infoQuery=$($field.InfoQuery) infoComboPresent=$($field.InfoComboPresent) infoItemPresent=$($field.InfoItemPresent) infoComboExact=$($field.InfoComboExact) infoItemExact=$($field.InfoItemExact) cbemComboQuery=$($field.OuterComboQuery) cbemComboExact=$($field.OuterComboExact) cbemEditQuery=$($field.OuterEditQuery) cbemEditExact=$($field.OuterEditExact)"
            Write-Host "SAVE_NATIVE_LABEL scan=$scanNumber editId=$($field.Edit.Id) targetClass=$($field.Target.Class) targetId=$($field.Target.Id) targetTab=$($field.TargetTabStop) labelSearch=$($field.LabelSearch) labelId=$($field.Label.Id) staticExact=$($field.StaticLabelExact) captionKind=$($field.CaptionKind) forwardClass=$($field.Forward.Class) forwardId=$($field.Forward.Id) forwardTab=$($field.ForwardTabStop) forwardToTarget=$($field.ForwardToTarget) forwardToInner=$($field.ForwardToInner) forwardToEdit=$($field.ForwardToEdit) forwardExact=$($field.ForwardTargetExact) oldLabelSearch=$($field.Prior.LabelSearch) oldPositive=$($field.Prior.Positive) diagnosticPositive=$($field.Positive)"
        }
    }
    Write-Host "SAVE_NATIVE_IDENTITY firstAffirmative=$($proof.FirstAffirmative) secondAffirmative=$($proof.SecondAffirmative) sameAffirmative=$($proof.SameAffirmative) sameEditInventory=$($proof.SameEditInventory) sameFilename=$($proof.SameFilename) positive=$($proof.Positive) diagnosticOnly=True noSaveAction=True"
    Assert-ExpectedFixturePath 'Save' $saved
    if((Get-Clipboard -Raw) -cne $text -or (Test-Path -LiteralPath $profile) -or (Test-Path -LiteralPath $saved)){throw 'Diagnostic changed clipboard, profile or absent export evidence.'}
    if((Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash -cne $sourceHash -or (Get-FileHash -LiteralPath $bad -Algorithm SHA256).Hash -cne $badHash -or
       (Get-FileHash -LiteralPath $manager.FullName -Algorithm SHA256).Hash -cne $managerHash -or
       (Get-FileHash -LiteralPath $recorder.FullName -Algorithm SHA256).Hash -cne $recorderHash){throw 'Fixture inputs or actual build artifacts changed.'}
    $diagnosticPositive=$proof.Positive
    $ok=$true
} catch {
    Show-ImportDiagnostic
    throw
} finally {
    try{if($null -ne $script:process){Stop-GgeUiaProcess $script:process $manager.FullName}}catch{if($ok){throw};Write-Warning 'Owned process cleanup failed; fixture preserved.'}
    try{Set-Clipboard -Value $(if($null -eq $clipBefore){''}else{$clipBefore})}catch{if($ok){throw};Write-Warning 'Clipboard restoration failed.'}
    if($null -ne $startupLog){if(!$ok){Show-GgeUiaStartupLog $startupLog}else{Remove-GgeUiaStartupLog $startupLog}}
    if($ok){
        if((Test-Path -LiteralPath $profile) -or (Test-Path -LiteralPath $saved)){throw 'Profile or export unexpectedly appeared; preserve fixture.'}
        $expected=@{'standalone.json'=$sourceHash;'malformed.json'=$badHash}
        $items=@(Get-ChildItem -LiteralPath $work -Force)
        if($items.Count -ne 2){throw 'Unexpected diagnostic fixture residue; preserve.'}
        foreach($item in $items){
            if(!$expected.ContainsKey($item.Name) -or $item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0 -or
               (Get-FileHash -LiteralPath $item.FullName -Algorithm SHA256).Hash -cne $expected[$item.Name]){throw 'Unexpected diagnostic fixture evidence; preserve.'}
            if(@(Get-Item -LiteralPath $item.FullName -Stream * | Where-Object Stream -CNE ':$DATA').Count -ne 0){throw 'Unexpected diagnostic fixture stream; preserve.'}
        }
        # Only known own exact per-leaf proofs; no recursive removal. Keep
        # evidence on any uncertainty. Hosted runner is disposable.
        foreach($item in $items){
            $current=Get-Item -LiteralPath $item.FullName
            if($current.PSIsContainer -or ($current.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0 -or
               (Get-FileHash -LiteralPath $current.FullName -Algorithm SHA256).Hash -cne $expected[$current.Name] -or
               @(Get-Item -LiteralPath $current.FullName -Stream * | Where-Object Stream -CNE ':$DATA').Count -ne 0){throw 'Diagnostic fixture changed before exact leaf cleanup; preserve.'}
            Remove-Item -LiteralPath $current.FullName
        }
        [IO.Directory]::Delete($work,$false)
    }
}
if(!$diagnosticPositive){throw 'No positively identified exact native Save filename and affirmative twice; no Save action attempted.'}
Write-Output 'PASS actual read-only Save native identity diagnostic only; existing source/UIA/Copy dispatch verified, no filename value or Save action, no export/profile creation.'
