# Isolated hosted read-only folder-modal observation, NOT conflict acceptance.
# No selection, SetValue, native/modal Invoke, cancel, game write or connection.
# Only exact transient Manager UI actions open the actual folder chooser.
# Native relation implementation is from the actual successful v3 file witness.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$ManagerExe)
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
if(!$IsWindows -or $env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or
   $env:GITHUB_REF -cne 'refs/heads/gge-diagnostic/owned-conflict-modal'){throw 'Isolated hosted modal diagnostic branch only.'}
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
. (Join-Path $PSScriptRoot '../../../scripts/owned-native-uia.ps1')
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class GgeConflictModalIdentity {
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
    // GPUI FOS_PICKFOLDERS is distinct from file import. Only these
    // closed field-label variants are classified; no actual label text is
    // emitted, and a known label alone never admits a native Edit.
    static string FieldCaptionKind(string caption) {
        switch(caption) {
            case "Folder:": case "Folder": case "Folder name:": case "Folder name":
            case "&Folder:": case "&Folder": case "Folder &name:": case "Folder &name":
            case "&Folder name:": case "&Folder name": return "folder";
            case "File name:": case "File name": case "Filename:": case "Filename":
            case "File &name:": case "File &name": case "&File name:": case "&File name": return "file-name";
            default:return "unrecognized";
        }
    }
    static bool FilenameCaption(string caption) {return FieldCaptionKind(caption)!="unrecognized";}
    public sealed class NativeEditObservation {
        public IntPtr Edit {get;internal set;} public IntPtr TabTarget {get;internal set;} public IntPtr Label {get;internal set;} public IntPtr ForwardTarget {get;internal set;}
        public ComboObservation Relation {get;internal set;}
        public int EditId {get;internal set;} public int ParentId {get;internal set;} public int TargetId {get;internal set;} public int LabelId {get;internal set;}
        public string ParentClass {get;internal set;} public string TargetClass {get;internal set;}
        public bool Active {get;internal set;} public bool WritableOrdinary {get;internal set;} public bool ComboRelation {get;internal set;} public bool OuterRelation {get;internal set;}
        public bool TabStopExact {get;internal set;} public bool StaticLabelExact {get;internal set;} public bool ExpectedFilenameCaption {get;internal set;} public bool ForwardTabExact {get;internal set;} public bool Positive {get;internal set;}
        public bool TargetHasTabStop {get;internal set;} public bool ForwardToTarget {get;internal set;} public bool ForwardToInner {get;internal set;} public bool ForwardToEdit {get;internal set;} public string LabelSearch {get;internal set;} public string FieldCaption {get;internal set;}
    }
    static NativeEditObservation ObserveEdit(IntPtr edit,IntPtr modal,IntPtr owner,uint pid) {
        var r=new NativeEditObservation{Edit=edit,EditId=-1,ParentId=-1,TargetId=-1,LabelId=-1,ParentClass="unavailable",TargetClass="unavailable",LabelSearch="not-admitted",FieldCaption="unrecognized",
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
                r.FieldCaption=r.StaticLabelExact?FieldCaptionKind(Caption(sibling,modal,owner,pid,"static")):"unrecognized";
                r.ExpectedFilenameCaption=r.FieldCaption!="unrecognized";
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
                    Style(next,out nextStyle)&&(nextStyle&TabStop)!=0&&FieldCaptionKind(Caption(sibling,modal,owner,pid,"static"))==r.FieldCaption;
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
    public sealed class CancelObservation {
        public IntPtr Hwnd {get;internal set;} public bool Present {get;internal set;} public bool Exact {get;internal set;}
        public bool Direct {get;internal set;} public int Id {get;internal set;} public bool Visible {get;internal set;}
        public bool Enabled {get;internal set;} public bool CaptionExact {get;internal set;} public bool Positive {get;internal set;}
    }
    public static CancelObservation ObserveCancel(IntPtr modal,IntPtr owner,uint pid) {
        var r=new CancelObservation{Id=-1};
        if(!Foreground(modal,owner,pid))return r;
        // Documented IDCANCEL is only corroboration; exact direct native
        // Button, same current ownership, enabled/visible and closed caption
        // are ALL required. This is observation, never a command or click.
        r.Hwnd=GetDlgItem(modal,2);var child=Child(r.Hwnd,modal,owner,pid);
        r.Present=child.Present;r.Exact=child.Exact&&child.Class=="button";r.Direct=child.Direct;
        r.Id=child.Id;r.Visible=child.Visible;r.Enabled=child.Enabled;
        if(!r.Exact||!r.Direct||r.Id!=2||!r.Visible||!r.Enabled)return r;
        var caption=Caption(r.Hwnd,modal,owner,pid,"button");
        r.CaptionExact=caption=="Cancel"||caption=="&Cancel";
        var post=Child(r.Hwnd,modal,owner,pid);
        r.Positive=r.CaptionExact&&post.Exact&&post.Direct&&post.Id==2&&post.Class=="button"&&post.Visible&&post.Enabled&&
            Foreground(modal,owner,pid)&&GetDlgItem(modal,2)==r.Hwnd;
        return r;
    }
}
'@
$root=(Get-Item -LiteralPath (Join-Path $PSScriptRoot '../../..')).FullName
$targetItem=Get-Item -LiteralPath (Join-Path $root 'target')
if(!$targetItem.PSIsContainer -or ($targetItem.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Expected ordinary hosted target root.'}
$target=$targetItem.FullName
$release=(Get-Item -LiteralPath (Join-Path (Join-Path $target 'x86_64-pc-windows-msvc') 'release')).FullName
$manager=Get-Item -LiteralPath $ManagerExe
if($manager.FullName -ine (Join-Path $release 'gge-manager.exe') -or $manager.PSIsContainer -or $manager.Length -le 0 -or ($manager.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Expected actual exact native Manager artifact.'}
$managerHash=(Get-FileHash -LiteralPath $manager.FullName -Algorithm SHA256).Hash
$profile=Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'io.voltcorelabs.gge.manager'
if(Test-Path -LiteralPath $profile){throw 'Hosted diagnostic requires absent fixed profile root; no store adoption.'}
$script:process=$null;$script:mainHwnd=0L;$script:modalHwnd=0L;$script:english=$false;$startupLog=$null
$desc=[Windows.Automation.TreeScope]::Descendants
$expectedButton='Select GTA V folder'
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
    $observed=[GgeConflictModalIdentity]::Observe([uint32]$script:process.Id,[IntPtr]$script:mainHwnd)
    if(!$observed.Complete -or $observed.Dialogs.Count -ne 1 -or $observed.Dialogs[0].ToInt64() -ne $script:modalHwnd -or
       ![GgeConflictModalIdentity]::Foreground([IntPtr]$script:modalHwnd,[IntPtr]$script:mainHwnd,[uint32]$script:process.Id)){throw 'Retained exact foreground modal changed.'}
    Assert-GgeUiaProcess $script:process $manager.FullName
}
function ModalRoot {
    $observation=[GgeConflictModalIdentity]::Observe([uint32]$script:process.Id,[IntPtr]$script:mainHwnd)
    if(!$observation.Complete -or $observation.Dialogs.Count -gt 1){throw 'Ambiguous or incomplete same-owner modal.'}
    if($observation.Dialogs.Count -ne 1){return $null}
    $observedHwnd=$observation.Dialogs[0].ToInt64()
    if($script:modalHwnd -ne 0 -and $script:modalHwnd -ne $observedHwnd){throw 'Retained exact modal replaced.'}
    $script:modalHwnd=$observedHwnd
    if(![GgeConflictModalIdentity]::Foreground([IntPtr]$script:modalHwnd,[IntPtr]$script:mainHwnd,[uint32]$script:process.Id)){return $null}
    Assert-Modal
    $element=[Windows.Automation.AutomationElement]::FromHandle([IntPtr]$script:modalHwnd)
    if($null -eq $element -or $element.Current.ProcessId -ne $script:process.Id -or [long]$element.Current.NativeWindowHandle -ne $script:modalHwnd){return $null}
    Assert-Modal
    Write-Host "FOLDER_MODAL_IDENTITY rootExact=True foregroundExact=True samePid=$($observation.SamePid) visible=$($observation.Visible) direct=$($observation.Direct)"
    return $element
}
function LabelClass([AllowNull()][string]$value){
    if([string]::IsNullOrEmpty($value)){return 'empty'}
    if($value -ceq $expectedButton){return 'expected-affirmative'}
    if($value -cin @('File name:','File name')){return 'expected-filename'}
    if($value -ceq 'Open'){return 'default-open'};if($value -ceq 'Save'){return 'default-save'};if($value -ceq 'Cancel'){return 'cancel'}
    return 'other-omitted'
}
function Observe-NativeAffirmative {
    Assert-Modal
    $actual=[GgeConflictModalIdentity]::Default([IntPtr]$script:modalHwnd,[IntPtr]$script:mainHwnd,[uint32]$script:process.Id)
    $metadata=[GgeConflictModalIdentity]::Child($actual.IdOkHwnd,[IntPtr]$script:modalHwnd,[IntPtr]$script:mainHwnd,[uint32]$script:process.Id)
    $caption='unavailable'
    if($metadata.Exact -and $metadata.Direct -and $metadata.Id -eq 1 -and $metadata.Class -ceq 'button' -and $metadata.Visible -and $metadata.Enabled){
        $caption=LabelClass ([GgeConflictModalIdentity]::Caption($actual.IdOkHwnd,[IntPtr]$script:modalHwnd,[IntPtr]$script:mainHwnd,[uint32]$script:process.Id,'button'))
    }
    $positive=$actual.QueryOk -and $actual.HasDefault -and $actual.Id -eq 1 -and $metadata.Exact -and $metadata.Direct -and $metadata.Class -ceq 'button' -and $metadata.Id -eq 1 -and $metadata.Visible -and $metadata.Enabled -and $caption -ceq 'expected-affirmative'
    Assert-Modal
    Write-Host "FOLDER_NATIVE_AFFIRMATIVE defaultQuery=$($actual.QueryOk) defaultId=$($actual.Id) idokExact=$($metadata.Exact) idokDirect=$($metadata.Direct) caption=$caption positive=$positive"
    return [pscustomobject]@{Positive=$positive;Hwnd=$actual.IdOkHwnd}
}
function Observe-NativeCancel {
    Assert-Modal
    $cancel=[GgeConflictModalIdentity]::ObserveCancel([IntPtr]$script:modalHwnd,[IntPtr]$script:mainHwnd,[uint32]$script:process.Id)
    Assert-Modal
    Write-Host "FOLDER_NATIVE_CANCEL present=$($cancel.Present) exact=$($cancel.Exact) direct=$($cancel.Direct) id=$($cancel.Id) visible=$($cancel.Visible) enabled=$($cancel.Enabled) captionExact=$($cancel.CaptionExact) positive=$($cancel.Positive)"
    return $cancel
}
function Observe-NativeFilename([string]$phase) {
    Assert-Modal
    $actual=[GgeConflictModalIdentity]::ObserveFilename([IntPtr]$script:modalHwnd,[IntPtr]$script:mainHwnd,[uint32]$script:process.Id)
    foreach($edit in $actual.Edits){
        # IDs, classes and closed relationship booleans only. No raw captions,
        # HWNDs, filename Edit values, paths or items are ever emitted.
        $relation=$edit.Relation
        Write-Host "FOLDER_NATIVE_COMBO phase=$phase editId=$($edit.EditId) innerId=$($relation.InnerId) innerExact=$($relation.InnerExact) innerVisible=$($relation.InnerVisible) innerEnabled=$($relation.InnerEnabled) directEditParent=$($relation.DirectEditParent) infoQuery=$($relation.InfoQuery) infoComboPresent=$($relation.InfoComboPresent) infoItemPresent=$($relation.InfoItemPresent) infoComboExact=$($relation.InfoComboExact) infoItemExact=$($relation.InfoItemExact) infoPositive=$($relation.InfoPositive) outerId=$($relation.OuterId) outerClass=$($relation.OuterClass) outerExact=$($relation.OuterExact) outerVisible=$($relation.OuterVisible) outerEnabled=$($relation.OuterEnabled) directInnerParent=$($relation.DirectInnerParent) outerComboQuery=$($relation.OuterComboQuery) outerEditQuery=$($relation.OuterEditQuery) outerComboExact=$($relation.OuterComboExact) outerEditExact=$($relation.OuterEditExact) outerPositive=$($relation.OuterPositive)"
        Write-Host "FOLDER_NATIVE_EDIT phase=$phase editId=$($edit.EditId) parentId=$($edit.ParentId) parentClass=$($edit.ParentClass) tabTargetId=$($edit.TargetId) tabTargetClass=$($edit.TargetClass) labelId=$($edit.LabelId) active=$($edit.Active) writableOrdinary=$($edit.WritableOrdinary) comboRelation=$($edit.ComboRelation) outerRelation=$($edit.OuterRelation) targetHasTabStop=$($edit.TargetHasTabStop) tabStopExact=$($edit.TabStopExact) labelSearch=$($edit.LabelSearch) staticLabelExact=$($edit.StaticLabelExact) expectedFieldCaption=$($edit.ExpectedFilenameCaption) captionKind=$($edit.FieldCaption) forwardToTarget=$($edit.ForwardToTarget) forwardToInner=$($edit.ForwardToInner) forwardToEdit=$($edit.ForwardToEdit) forwardTabExact=$($edit.ForwardTabExact) positive=$($edit.Positive)"
    }
    Assert-Modal
    Write-Host "FOLDER_NATIVE_FIELD phase=$phase complete=$($actual.Complete) visited=$($actual.Visited) nativeEdits=$($actual.EditCount) visible=$($actual.Visible) combos=$($actual.ComboCount) comboEx=$($actual.ComboExCount) static=$($actual.StaticCount) directUi=$($actual.DirectUiCount) positive=$($actual.Positive.Count)"
    return $actual
}
# Private inert fixture only. It is never selected or entered in this
# observation. CreateNew and exact nonrecursive cleanup preserve unknowns.
$fixtureRoot=Join-Path $target ('gge-conflict-modal-'+[Guid]::NewGuid().ToString('N'))
if(Test-Path -LiteralPath $fixtureRoot){throw 'Private folder fixture collision.'}
$fixture=New-Item -ItemType Directory -Path $fixtureRoot
if(!$fixture.PSIsContainer -or $fixture.FullName -cne $fixtureRoot -or $fixture.Parent.FullName -cne $target -or ($fixture.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Expected ordinary private folder fixture.'}
$marker=Join-Path $fixture.FullName 'ReShade.ini'
$stream=[IO.File]::Open($marker,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
try{$bytes=[Text.Encoding]::ASCII.GetBytes('Hosted inert folder observation');$stream.Write($bytes,0,$bytes.Length);$stream.Flush($true)}finally{$stream.Dispose()}
$markerHash=(Get-FileHash -LiteralPath $marker -Algorithm SHA256).Hash
try{
    $startupLog=New-GgeUiaStartupLog $target
    $script:process=Start-Process -FilePath $manager.FullName -PassThru -WindowStyle Normal -WorkingDirectory $fixture.FullName -RedirectStandardError $startupLog.Stderr
    Assert-GgeUiaProcess $script:process $manager.FullName
    [void](Wait-Observed {Read-Main} 'initial offline Manager')
    Invoke-MainButton 'language' 'Switch to English';$script:english=$true
    [void](Wait-Observed {Read-Main} 'English offline Manager')
    Invoke-MainButton 'game-folder' 'Choose folder'
    [void](Wait-Observed {ModalRoot} 'exact foreground native folder modal root')
    # Prove direct retained main provider remains readable WHILE the owned
    # native chooser is foreground. No all-PID root enumeration and no
    # inference of a previous report: this is only the first busy panel.
    [void](Wait-Observed {
        Assert-Modal
        $doc=Read-Main;if($null -eq $doc){return}
        $status=Find-Id $doc 'game-conflict-status'
        if($null -ne $status -and $status.Current.ProcessId -eq $script:process.Id -and
           $status.Current.Name -ceq 'Checking selected sources; prior report retired.' -and
           $null -eq (Find-Id $doc 'game-conflict-counts') -and $null -eq (Find-Id $doc 'game-conflict-marker-dxgi.dll')){return $true}
    } 'retained main busy panel while exact folder modal foreground')
    Assert-Modal
    Write-Host 'FOLDER_MODAL_IDENTITY retainedMainBusyPanel=True countsAbsent=True diagnosticOnly=True'
    $nativeButtonBefore=Observe-NativeAffirmative
    $cancelBefore=Observe-NativeCancel
    $nativeBefore=Observe-NativeFilename 'first'
    $nativeAfter=Observe-NativeFilename 'second'
    $cancelAfter=Observe-NativeCancel
    $nativeButtonAfter=Observe-NativeAffirmative
    $sameNativeField=$nativeBefore.Complete -and $nativeAfter.Complete -and $nativeBefore.Positive.Count -eq 1 -and $nativeAfter.Positive.Count -eq 1 -and
        $nativeBefore.Positive[0].OuterRelation -and $nativeAfter.Positive[0].OuterRelation -and
        $nativeBefore.Positive[0].Relation.OuterComboExact -and $nativeAfter.Positive[0].Relation.OuterComboExact -and
        $nativeBefore.Positive[0].Relation.OuterEditExact -and $nativeAfter.Positive[0].Relation.OuterEditExact -and
        $nativeBefore.Positive[0].Edit -eq $nativeAfter.Positive[0].Edit -and $nativeBefore.Positive[0].TabTarget -eq $nativeAfter.Positive[0].TabTarget -and
        $nativeBefore.Positive[0].Label -eq $nativeAfter.Positive[0].Label -and $nativeBefore.Positive[0].ForwardTarget -eq $nativeAfter.Positive[0].ForwardTarget -and
        $nativeBefore.Positive[0].FieldCaption -ceq $nativeAfter.Positive[0].FieldCaption -and
        $nativeBefore.Positive[0].EditId -eq $nativeAfter.Positive[0].EditId -and $nativeBefore.Positive[0].TargetId -eq $nativeAfter.Positive[0].TargetId -and
        $nativeBefore.Positive[0].LabelId -eq $nativeAfter.Positive[0].LabelId -and
        $nativeBefore.Positive[0].Relation.Inner -eq $nativeAfter.Positive[0].Relation.Inner -and $nativeBefore.Positive[0].Relation.Outer -eq $nativeAfter.Positive[0].Relation.Outer -and
        $nativeBefore.Positive[0].Relation.InnerId -eq $nativeAfter.Positive[0].Relation.InnerId -and $nativeBefore.Positive[0].Relation.OuterId -eq $nativeAfter.Positive[0].Relation.OuterId
    $sameNativeButton=$nativeButtonBefore.Positive -and $nativeButtonAfter.Positive -and $nativeButtonBefore.Hwnd -eq $nativeButtonAfter.Hwnd
    $sameNativeCancel=$cancelBefore.Positive -and $cancelAfter.Positive -and $cancelBefore.Hwnd -eq $cancelAfter.Hwnd -and $cancelBefore.Hwnd -ne $nativeButtonBefore.Hwnd
    Assert-Modal
    Write-Host "FOLDER_NATIVE_IDENTITY affirmativePositive=$sameNativeButton fieldPositive=$sameNativeField cancelPositive=$sameNativeCancel diagnosticOnly=True"
    if(!$sameNativeButton -or !$sameNativeField -or !$sameNativeCancel){throw 'Positive exact native folder modal semantic identities not observed; no action taken.'}
    Write-Output 'PASS positive actual owned native folder modal identity observation ONLY; no folder selection, values, cancel or affirmative action.'
} finally {
    if($null -ne $script:process){Stop-GgeUiaProcess $script:process $manager.FullName}
    if($null -ne $startupLog){Show-GgeUiaStartupLog $startupLog;Remove-GgeUiaStartupLog $startupLog}
    if(Test-Path -LiteralPath $profile){throw 'Read-only folder modal diagnostic unexpectedly created profile data; preserve.'}
    if((Get-FileHash -LiteralPath $manager.FullName -Algorithm SHA256).Hash -cne $managerHash){throw 'Manager artifact changed; preserve.'}
    $finalFolder=Get-Item -LiteralPath $fixtureRoot
    if(!$finalFolder.PSIsContainer -or $finalFolder.FullName -cne $fixture.FullName -or $finalFolder.Parent.FullName -cne $target -or
       ($finalFolder.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Private folder fixture changed; preserve.'}
    $items=@(Get-ChildItem -LiteralPath $finalFolder.FullName -Force)
    if($items.Count -ne 1 -or $items[0].FullName -cne $marker -or $items[0].PSIsContainer -or $items[0].LinkType -or
       ($items[0].Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0 -or
       (Get-FileHash -LiteralPath $marker -Algorithm SHA256).Hash -cne $markerHash -or
       @(Get-Item -LiteralPath $marker -Stream * | Where-Object Stream -CNE ':$DATA').Count -ne 0){throw 'Private inert marker changed; preserve.'}
    Remove-Item -LiteralPath $marker
    [IO.Directory]::Delete($finalFolder.FullName,$false)
}
