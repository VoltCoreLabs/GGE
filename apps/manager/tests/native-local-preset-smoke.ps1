# Actual native local preset UIA, disposable GitHub-hosted Windows ONLY.
# The fixed KnownFolder app ID must be absent. No game/peer/runtime actions.
# A separate existing-only Rust observer validates canonical persisted records.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$ManagerExe,
    [Parameter(Mandatory)][string]$InspectorExe
)
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
if(!$IsWindows -or $env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted'){throw 'Hosted Windows local preset fixture only.'}
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
. (Join-Path $PSScriptRoot '../../../scripts/owned-native-uia.ps1')
$root=(Get-Item -LiteralPath (Join-Path $PSScriptRoot '../../..')).FullName
$release=Join-Path $root 'target/x86_64-pc-windows-msvc/release'
function ExactArtifact([string]$path,[string]$relative){
    $item=Get-Item -LiteralPath $path
    $expected=Join-Path $release $relative
    if($item.FullName -ine $expected -or $item.PSIsContainer -or $item.Length -le 0 -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw "Expected exact built release fixture artifact: $relative"}
    return $item
}
$manager=ExactArtifact $ManagerExe 'gge-manager.exe'
$inspector=ExactArtifact $InspectorExe 'examples/preset_ui_inspect.exe'
$managerSha=(Get-FileHash -LiteralPath $manager.FullName -Algorithm SHA256).Hash
$inspectorSha=(Get-FileHash -LiteralPath $inspector.FullName -Algorithm SHA256).Hash
$local=[Environment]::GetFolderPath('LocalApplicationData')
$localItem=Get-Item -LiteralPath $local
if(!$localItem.PSIsContainer -or ($localItem.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0 -or
   $localItem.FullName -ine [IO.Path]::GetFullPath($env:LOCALAPPDATA)){throw 'Exact known folder must match the independent observer environment.'}
$app=Join-Path $localItem.FullName 'io.voltcorelabs.gge.manager'
if(Test-Path -LiteralPath $app){throw 'Preset UIA requires a previously absent fixed app-data directory; no existing store adopted or moved.'}
$history=Join-Path $app 'gge-preset-history-v1'
$profileOwner=Join-Path $app 'gge-preset-owner-v1'
$script:storeId=$null
$script:knownFiles=@{}
$script:knownIdentities=@{}
$script:process=$null
$startupLog=$null
$smokeFailed=$false
$script:hwnd=0L
$script:english=$false
$script:successful=$false
$clipBefore=Get-Clipboard -Raw
$desc=[Windows.Automation.TreeScope]::Descendants
function IdCondition([string]$id){[Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::AutomationIdProperty,$id)}
function Find-Id($doc,[string]$id){
    $items=$doc.FindAll($desc,(IdCondition $id))
    if($items.Count -gt 1){throw "Ambiguous owned GPUI control: $id"}
    if($items.Count -eq 1){return $items[0]}
    return $null
}
function Assert-Process {
    Assert-GgeUiaProcess $script:process $manager.FullName
}
function Read-Document {
    Assert-Process
    $windows=@(Get-OwnedUiaRoots $script:process $manager.FullName $script:hwnd)
    $docs=@()
    foreach($window in $windows){
        $doc=Find-OwnedDocument $window.Root 'manager-main'
        if($null -eq $doc){continue}
        $docs += [pscustomobject]@{Doc=$doc;Hwnd=$window.Hwnd}
    }
    if($docs.Count -gt 1){throw 'Ambiguous owned Manager workspace.'}
    if($docs.Count -eq 0){return $null}
    $doc=$docs[0].Doc
    $offline=Find-Id $doc 'engine-status'
    $lab=Find-Id $doc 'lab-status'
    $install=Find-Id $doc 'game-install'
    $expectedEngine=if($script:english){'Engine disconnected'}else{'Движок не подключён'}
    $expectedLab=if($script:english){'No lab connection.'}else{'Нет соединения со стендом.'}
    if($null -eq $offline -or $null -eq $lab -or $null -eq $install -or
       $offline.Current.Name -cne $expectedEngine -or $lab.Current.Name -cne $expectedLab){return $null}
    if($install.Current.IsEnabled -or $null -ne (Find-Id $doc 'lab-session') -or $null -ne (Find-Id $doc 'lab-ack')){throw 'Local-only fixture obtained unexpected game/runtime authority.'}
    if($script:hwnd -eq 0){$script:hwnd=$docs[0].Hwnd}
    return $doc
}
function Wait-Ui([scriptblock]$Predicate,[string]$Description,[int]$Seconds=15){
    $timer=[Diagnostics.Stopwatch]::StartNew()
    do{
        try{
            $doc=Read-Document
            if($null -ne $doc){
                $value=& $Predicate $doc
                if($null -ne $value -and $value -ne $false){return $value}
            }
        }catch [Windows.Automation.ElementNotAvailableException]{}
        Start-Sleep -Milliseconds 100
    }while($timer.Elapsed.TotalSeconds -lt $Seconds)
    Show-OwnedUiaFailure $script:process $manager.FullName $script:hwnd "manager-main preset receipt"
    throw "Timeout waiting for exact owned UIA receipt: $Description"
}
function Get-Control([string]$Id,[string]$Name='',[switch]$Enabled){
    Wait-Ui {
        param($doc)
        $item=Find-Id $doc $Id
        if($null -ne $item -and $item.Current.ProcessId -eq $script:process.Id -and (!$Name -or $item.Current.Name -ceq $Name) -and (!$Enabled -or $item.Current.IsEnabled)){return $item}
    } "$Id $Name"
}
function Assert-CurrentControl($item){
    Assert-Process
    if(![GgeOwnedNativeWindows]::Owns([IntPtr]$script:hwnd,[uint32]$script:process.Id) -or
       ![GgeOwnedNativeWindows]::IsWindowVisible([IntPtr]$script:hwnd) -or
       $item.Current.ProcessId -ne $script:process.Id -or !$item.Current.IsEnabled){throw 'Owned local preset control authority changed.'}
}
function Invoke-Control([string]$Id,[string]$Name=''){
    $item=Get-Control $Id $Name -Enabled
    if($item.Current.ControlType -ne [Windows.Automation.ControlType]::Button){throw "Expected native UIA button: $Id"}
    Assert-CurrentControl $item
    $item.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
}
function Set-Editor([string]$Id,[string]$Text){
    $item=Get-Control $Id '' -Enabled
    if($item.Current.ControlType -ne [Windows.Automation.ControlType]::Edit){throw "Expected native UIA editor: $Id"}
    $value=$item.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern)
    if($value.Current.IsReadOnly){throw "Unexpected read-only editor: $Id"}
    Assert-CurrentControl $item
    $value.SetValue($Text)
    [void](Wait-Ui {
        param($doc)
        $fresh=Find-Id $doc $Id
        if($null -ne $fresh -and $fresh.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq $Text){return $true}
    } "$Id exact native editable value")
}
function Assert-Disabled([string]$Id) {
    $item=Get-Control $Id
    if($item.Current.IsEnabled){throw "Expected disabled action: $Id"}
}
function ExactFiles([int]$revision) {
    if($revision -lt 1 -or $revision -gt 16){throw 'Unexpected fixture revision bound.'}
    foreach($dir in @($app,$history)){
        $item=Get-Item -LiteralPath $dir
        if(!$item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Fixture directory changed/refused.'}
        if(@(Get-Item -LiteralPath $dir -Stream * | Where-Object Stream -CNE ':$DATA').Count -ne 0){throw 'Unexpected named stream on fixture directory; preserve all.'}
    }
    $top=@(Get-ChildItem -LiteralPath $app -Force | Sort-Object Name -CaseSensitive)
    if(($top.Name -join '|') -cne 'gge-preset-history-v1|gge-preset-owner-stage-001.gge|gge-preset-owner-v1'){throw 'Unexpected app-data contents; preserve all.'}
    $wanted=@('owner')+@(1..$revision | ForEach-Object {'rev-{0:d3}.gge' -f $_})+@(1..$revision | ForEach-Object {'stage-{0:d3}.gge' -f $_})
    $actual=@(Get-ChildItem -LiteralPath $history -Force | Sort-Object Name -CaseSensitive)
    if(($actual.Name -join '|') -cne ($wanted -join '|')){throw 'Unexpected store history contents; preserve all.'}
    $files=@{}
    foreach($path in @($profileOwner,(Join-Path $app 'gge-preset-owner-stage-001.gge'))+@($actual.FullName)){
        $item=Get-Item -LiteralPath $path
        if($item.PSIsContainer -or $item.Length -le 0 -or $item.Length -gt 256KB -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0){throw 'Unexpected fixture record.'}
        $streams=@(Get-Item -LiteralPath $path -Stream * )
        if($streams.Count -ne 1 -or $streams[0].Stream -cne ':$DATA'){throw 'Unexpected named stream on fixture record; preserve all.'}
        $files[$item.FullName]=(Get-FileHash -LiteralPath $item.FullName -Algorithm SHA256).Hash
    }
    foreach($path in $script:knownFiles.Keys){
        if(!$files.ContainsKey($path) -or $files[$path] -cne $script:knownFiles[$path]){throw 'Previously published record changed; preserve all.'}
    }
    return $files
}
function Read-Store([int]$revision,[switch]$AfterExit){
    $files=ExactFiles $revision
    $raw=[Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($profileOwner))
    if($raw -cnotmatch '^GGE managed preset owner 1\n([0-9a-f]{12}4[0-9a-f]{3}[89ab][0-9a-f]{15})\n\z'){throw 'Invalid exact native owner receipt.'}
    $id=$Matches[1]
    if($null -eq $script:storeId){$script:storeId=$id}
    if($id -cne $script:storeId){throw 'Store owner changed.'}
    if(!$AfterExit){Assert-Process}
    $observed=& $inspector.FullName $script:storeId
    if($LASTEXITCODE -ne 0 -or @($observed).Count -ne 1 -or $observed.Length -gt 256KB){throw 'Read-only existing canonical store observer failed.'}
    $view=$observed | ConvertFrom-Json -Depth 16
    if($view.schema_version -ne 1 -or $view.store_id -cne $script:storeId -or $view.revision -ne $revision -or
       @($view.profiles).Count -lt 3 -or @($view.profiles).Count -gt 7){throw 'Exact persisted catalogue observation mismatch.'}
    # The independent observer pins actual by-handle identities. Stage names
    # are not debris: the accepted native store intentionally publishes hardlinks.
    # All pairs must have exactly two native links, the history marker one.
    $identities=@{}
    foreach($row in @($view.files)){
        if($row.relative -cnotmatch '^(?:gge-preset-owner-v1|gge-preset-owner-stage-001\.gge|gge-preset-history-v1/(?:owner|(?:rev|stage)-[0-9]{3}\.gge))$' -or
           $row.native_id -cnotmatch '^[0-9a-f]{16}:[0-9a-f]{32}$' -or $row.sha256 -cnotmatch '^[0-9a-f]{64}$'){
            throw 'Invalid native fixture file observation.'
        }
        $path=Join-Path $app $row.relative
        $expectedLinks=if($row.relative -ceq 'gge-preset-history-v1/owner'){1}else{2}
        if(!$files.ContainsKey($path) -or $identities.ContainsKey($path) -or $row.links -ne $expectedLinks -or
           $row.sha256 -cne $files[$path].ToLowerInvariant()){
            throw 'Native file identity/link-count/hash receipt differs from exact named inventory.'
        }
        $identities[$path]="$($row.native_id)|$($row.links)"
    }
    if($identities.Count -ne $files.Count){throw 'Native receipt omitted an exact owner/stage/revision name.'}
    foreach($path in $script:knownIdentities.Keys){
        if(!$identities.ContainsKey($path) -or $identities[$path] -cne $script:knownIdentities[$path]){throw 'Previously observed native identity changed; preserve all.'}
    }
    $script:knownFiles=$files
    $script:knownIdentities=$identities
    [void](ExactFiles $revision)
    return $view
}
function Wait-Revision([int]$Revision,[string]$Status='Local revision saved'){
    [void](Wait-Ui {
        param($doc)
        $statusControl=Find-Id $doc 'preset-status'
        $receipt=Find-Id $doc 'preset-local-receipt'
        $open=Find-Id $doc 'preset-open'
        if($null -ne $statusControl -and $null -ne $receipt -and $null -ne $open -and $open.Current.IsEnabled -and
           $statusControl.Current.Name -ceq $Status -and $receipt.Current.Name -ceq
           "Revision: $Revision · Local receipt: $(if($Status -ceq 'Local revision saved'){'File synced and publication visible'}else{'—'})"){return $true}
    } "revision=$Revision $Status")
    return Read-Store $Revision
}
function Profile($view,[string]$id){
    $rows=@($view.profiles|Where-Object id -CEQ $id)
    if($rows.Count -ne 1){throw "Expected exact unique profile $id"}
    return $rows[0]
}
function NamedCustom($view,[string]$name){
    $rows=@($view.profiles|Where-Object {$_.name -ceq $name -and !$_.builtin})
    if($rows.Count -ne 1 -or $rows[0].id -cnotmatch '^custom:[0-9a-f]{12}4[0-9a-f]{3}[89ab][0-9a-f]{15}$'){throw "Expected exact new canonical custom profile: $name"}
    return $rows[0]
}
function Assert-Profile($row,[string]$Original,[string]$Current){
    if($row.original_json -cne $Original -or $row.current_json -cne $Current){throw "Canonical original/current bytes changed unexpectedly: $($row.name)"}
}
function Assert-Active($view,[string]$id,[int]$Count){
    if($view.active_profile -cne $id -or @($view.profiles).Count -ne $Count){throw "Unexpected active profile/catalogue size: $id"}
    $selected=Get-Control "profile-$id"
    if($selected.Current.IsEnabled -or !$selected.Current.Name.Contains(' ✓')){throw 'Exact selected profile button was not rendered.'}
    foreach($old in $script:builtins){
        $now=Profile $view $old.id
        if(!$now.builtin){throw 'Built-in profile ceased to be immutable.'}
        Assert-Profile $now $old.original_json $old.current_json
    }
}
function Read-CopyRequest($doc){
    $node=Find-Id $doc 'readonly-json-copy-receipt'
    if($null -eq $node){return [pscustomobject]@{Generation=[UInt64]0; Source=''}}
    if($node.Current.ProcessId -ne $script:process.Id){throw 'Copy request receipt belongs to a different process.'}
    $name=$node.Current.Name
    $match=[regex]::Match($name,'^Last read-only JSON copy requested: (preset-file-source|local-current|local-original|recovery-current|recovery-original) · Request: ([1-9][0-9]{0,19})$',[Text.RegularExpressions.RegexOptions]::CultureInvariant)
    $generation=[UInt64]0
    if(!$match.Success -or ![UInt64]::TryParse($match.Groups[2].Value,[Globalization.NumberStyles]::None,[Globalization.CultureInfo]::InvariantCulture,[ref]$generation) -or $generation -eq 0){throw 'Malformed closed copy request receipt.'}
    return [pscustomobject]@{Generation=$generation; Source=$match.Groups[1].Value}
}
function Copy-Json([string]$id,[string]$expected){
    if($id -cnotin @('preset-file-source-copy','local-current-copy','local-original-copy','recovery-current-copy','recovery-original-copy') -or [string]::IsNullOrEmpty($expected)){throw 'Invalid exact copy fixture scope.'}
    $source=$id.Substring(0,$id.Length-5)
    $prior=Wait-Ui {param($doc) Read-CopyRequest $doc} 'prior closed copy request receipt'
    if($prior.Generation -eq [UInt64]::MaxValue){throw 'Copy request generation exhausted.'}
    $next=[UInt64]($prior.Generation+[UInt64]1)
    $sentinel="gge-ui-preset-clipboard-$([Guid]::NewGuid().ToString('N'))"
    Set-Clipboard -Value $sentinel
    if((Get-Clipboard -Raw) -cne $sentinel){throw "Exact clipboard sentinel not observed before Copy JSON: $id"}
    # One fresh bound native action only. Wait for its own rendered request
    # receipt before reading the clipboard again; requesting is not success.
    Invoke-Control $id 'Copy JSON'
    $script:copyRequestStale=$false
    try{
        [void](Wait-Ui {
            param($doc)
            $receipt=Read-CopyRequest $doc
            if($receipt.Generation -gt $next -or ($receipt.Generation -eq $next -and $receipt.Source -cne $source)){throw 'Unexpected copy request generation or closed source.'}
            if($null -ne (Find-Id $doc 'stale-action')){$script:copyRequestStale=$true;return $null}
            if($receipt.Generation -eq $next -and $receipt.Source -ceq $source){return $true}
        } "fresh exact bound Copy JSON request: $id" 8)
    }catch{
        Write-Output "COPY_JSON_REQUEST_UNCONFIRMED source=$source staleActionObserved=$script:copyRequestStale"
        throw
    }
    # The receipt is deliberately not clipboard success. Exact raw bytes are
    # still required, with only bounded independent reads and no re-invoke.
    $timer=[Diagnostics.Stopwatch]::StartNew();$observation='not_read'
    do{
        try{
            $actual=Get-Clipboard -Raw
            if($actual -ceq $expected){return}
            $observation=if($actual -ceq $sentinel){'sentinel_unchanged'}elseif([string]::IsNullOrEmpty($actual)){'empty'}else{'different'}
        }catch{$observation='read_unavailable'}
        Start-Sleep -Milliseconds 100
    }while($timer.Elapsed.TotalSeconds -lt 8)
    throw "Actual native Copy JSON returned different bytes: $id (request settled; observation=$observation)"
}
function RawPayload([int]$revision){
    $file=Join-Path $history ('rev-{0:d3}.gge' -f $revision)
    $bytes=[IO.File]::ReadAllBytes($file)
    $header=[Text.Encoding]::ASCII.GetBytes("GGE local preset 1`n$script:storeId`n$revision`n")
    if($bytes.Length -le $header.Length -or [Convert]::ToBase64String($bytes,0,$header.Length) -cne [Convert]::ToBase64String($header)){throw 'Exact raw revision header mismatch.'}
    return [Convert]::ToBase64String($bytes,$header.Length,$bytes.Length-$header.Length)
}
try{
    if([string]::IsNullOrWhiteSpace($env:RUNNER_TEMP)){throw 'Hosted runner temp unavailable.'}
    $startupLog=New-GgeUiaStartupLog $env:RUNNER_TEMP
    $script:process=Start-Process -FilePath $manager.FullName -PassThru -WindowStyle Normal -RedirectStandardError $startupLog.Stderr
    Assert-Process
    [void](Wait-Ui {param($doc) $s=Find-Id $doc 'preset-status';if($null -ne $s -and $s.Current.Name -ceq 'Нет локальной версии'){return $true}} 'fresh RU offline' 35)
    if(Test-Path -LiteralPath $app){throw 'Manager initialized profile store without explicit action.'}
    Invoke-Control 'language' 'Switch to English'
    $script:english=$true
    [void](Wait-Ui {param($doc) $s=Find-Id $doc 'preset-status';if($null -ne $s -and $s.Current.Name -ceq 'No local revision'){return $true}} 'same-window EN offline')
    Invoke-Control 'preset-open' 'Open / initialize'
    $v1=Wait-Revision 1
    $script:builtins=@($v1.profiles | Where-Object builtin)
    if($script:builtins.Count -ne 3){throw 'Expected three immutable built-in profiles.'}
    Assert-Active $v1 'builtin:natural' 3
    $natural=(Profile $v1 'builtin:natural').current_json
    Assert-Disabled 'preset-save'
    Set-Editor 'preset-name' 'UIA Alpha'
    Invoke-Control 'preset-create' 'Create'
    $v2=Wait-Revision 2
    $alpha=NamedCustom $v2 'UIA Alpha'
    Assert-Active $v2 'builtin:natural' 4
    $alphaOriginal=$natural.Replace('"preset_name":"Natural"','"preset_name":"UIA Alpha"')
    if($alphaOriginal -ceq $natural){throw 'Expected canonical name substitution.'}
    Assert-Profile $alpha $alphaOriginal $alphaOriginal
    Invoke-Control "profile-$($alpha.id)"
    $v3=Wait-Revision 3
    Assert-Active $v3 $alpha.id 4
    Assert-Profile (Profile $v3 $alpha.id) $alphaOriginal $alphaOriginal
    Set-Editor 'preset-name' 'UIA Renamed'
    Invoke-Control 'preset-rename' 'Rename'
    $v4=Wait-Revision 4
    Assert-Active $v4 $alpha.id 4
    $renamed=$alphaOriginal.Replace('"preset_name":"UIA Alpha"','"preset_name":"UIA Renamed"')
    Assert-Profile (Profile $v4 $alpha.id) $alphaOriginal $renamed
    # Invalid actual editor value must not admit save/import or create a record.
    Set-Editor 'preset-editor' '{'
    Assert-Disabled 'preset-save'
    Assert-Disabled 'preset-import'
    [void](Get-Control 'preset-draft-status' 'Draft comparison unavailable: current confirmed custom profile and valid bound draft required.')
    [void](Wait-Ui {param($doc) if($null -eq (Find-Id $doc 'preset-draft-gpu-ms') -and $null -eq (Find-Id $doc 'preset-draft-G02-intensity')){return $true}} 'invalid draft has no typed preview rows')
    # Review a destructive in-memory replacement, then cancel. Invalid raw
    # text is still the exact draft; no Save or new revision is admitted.
    Invoke-Control 'preset-exports' 'Saved JSON / original JSON'
    Invoke-Control 'preset-use-saved' 'Review replacing draft with saved JSON'
    [void](Get-Control 'preset-replace-draft-review' 'Replace the unsaved draft with the currently saved profile? Draft changes will be lost. The file will not change.')
    $invalidEditor=Get-Control 'preset-editor'
    if($invalidEditor.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).Current.Value -cne '{'){throw 'Review changed invalid draft.'}
    Invoke-Control 'preset-replace-draft-cancel' 'Cancel · keep draft'
    [void](Wait-Ui {
        param($doc)
        $editor=Find-Id $doc 'preset-editor'
        if($null -ne $editor -and $editor.Current.ProcessId -eq $script:process.Id -and
           $editor.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq '{' -and
           $null -eq (Find-Id $doc 'preset-replace-draft-confirm')){return $true}
    } 'cancel preserves exact invalid draft and retires replacement')
    Assert-Disabled 'preset-save'
    Invoke-Control 'preset-exports' 'Saved JSON / original JSON'
    $unchanged=Read-Store 4
    Assert-Active $unchanged $alpha.id 4
    Assert-Profile (Profile $unchanged $alpha.id) $alphaOriginal $renamed
    # Read-only selection view search. Active Renamed stays pinned even
    # when only Natural matches or no names match; other action panels remain.
    $filterRaw4=RawPayload 4
    $filterDraft=Get-Control 'preset-editor'
    $filterDraftBytes=$filterDraft.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).Current.Value
    $filterClipboard=Get-Clipboard -Raw
    Set-Editor 'preset-filter-query' 'nAtUrAl'
    [void](Wait-Ui {
        param($doc)
        $status=Find-Id $doc 'preset-filter-status'
        $selected=Find-Id $doc "profile-$($alpha.id)"
        $naturalNode=Find-Id $doc 'profile-builtin:natural'
        if($null -ne $status -and $null -ne $selected -and $null -ne $naturalNode -and
           $status.Current.Name -ceq 'Matches: 1 of 4 · Selected profile outside filter: shown' -and
           !$selected.Current.IsEnabled -and $selected.Current.Name.EndsWith(' · outside filter',[StringComparison]::Ordinal) -and
           $naturalNode.Current.IsEnabled -and $null -eq (Find-Id $doc 'profile-builtin:cinematic') -and
           $null -eq (Find-Id $doc 'profile-builtin:performance')){return $true}
    } 'actual case-insensitive name filter with active pinned exactly once')
    Set-Editor 'preset-filter-query' 'No matching fixture name'
    [void](Wait-Ui {
        param($doc)
        $status=Find-Id $doc 'preset-filter-status'
        $selected=Find-Id $doc "profile-$($alpha.id)"
        if($null -ne $status -and $null -ne $selected -and
           $status.Current.Name -ceq 'Matches: 0 of 4 · Selected profile outside filter: shown' -and
           !$selected.Current.IsEnabled -and $selected.Current.Name.EndsWith(' · outside filter',[StringComparison]::Ordinal) -and
           $null -eq (Find-Id $doc 'profile-builtin:natural') -and
           $null -eq (Find-Id $doc 'profile-builtin:cinematic') -and
           $null -eq (Find-Id $doc 'profile-builtin:performance')){return $true}
    } 'zero matching names, active still visible')
    Invoke-Control 'preset-filter-clear' 'Clear name and category'
    [void](Get-Control 'preset-filter-status' 'Matches: 4 of 4 · Selected profile matches filter')
    Invoke-Control 'preset-filter-builtin' 'Built-in'
    [void](Get-Control 'preset-filter-status' 'Matches: 3 of 4 · Selected profile outside filter: shown')
    Set-Editor 'preset-filter-query' 'renamed'
    [void](Get-Control 'preset-filter-status' 'Matches: 0 of 4 · Selected profile outside filter: shown')
    Invoke-Control 'preset-filter-clear' 'Clear name and category'
    [void](Get-Control 'preset-filter-status' 'Matches: 4 of 4 · Selected profile matches filter')
    Invoke-Control 'preset-filter-v1' 'v1'
    [void](Get-Control 'preset-filter-status' 'Matches: 0 of 4 · Selected profile outside filter: shown')
    Invoke-Control 'preset-filter-clear' 'Clear name and category'
    [void](Wait-Ui {
        param($doc)
        $status=Find-Id $doc 'preset-filter-status'
        $query=Find-Id $doc 'preset-filter-query'
        $all=Find-Id $doc 'preset-filter-all'
        $selected=Find-Id $doc "profile-$($alpha.id)"
        $editor=Find-Id $doc 'preset-editor'
        if($null -ne $status -and $null -ne $query -and $null -ne $all -and $null -ne $selected -and $null -ne $editor -and
           $status.Current.Name -ceq 'Matches: 4 of 4 · Selected profile matches filter' -and !$all.Current.IsEnabled -and
           !$selected.Current.IsEnabled -and !$selected.Current.Name.EndsWith(' · outside filter',[StringComparison]::Ordinal) -and
           $query.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq '' -and
           $editor.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq $filterDraftBytes -and
           $null -ne (Find-Id $doc 'profile-builtin:natural') -and $null -ne (Find-Id $doc 'profile-builtin:cinematic') -and
           $null -ne (Find-Id $doc 'profile-builtin:performance') -and $null -eq (Find-Id $doc 'stale-action')){return $true}
    } 'clear restores old selection view and exact editor bytes')
    $filterAfter=Read-Store 4
    Assert-Active $filterAfter $alpha.id 4
    Assert-Profile (Profile $filterAfter $alpha.id) $alphaOriginal $renamed
    if((RawPayload 4) -cne $filterRaw4 -or (Get-Clipboard -Raw) -cne $filterClipboard){throw 'View-only filter changed exact local revision or clipboard.'}
    $changed=$renamed.Replace('"target_extra_gpu_ms":1.5','"target_extra_gpu_ms":1.25').Replace('"intensity":0.0','"intensity":0.25')
    if($changed -ceq $renamed -or !$changed.Contains('"target_extra_gpu_ms":1.25') -or !$changed.Contains('"intensity":0.25')){throw 'Expected distinct valid local-only fixture settings.'}
    # Restore the valid unchanged draft after the invalid raw-editor witness;
    # then perform the actual numeric edit through the bounded v2 field.
    Set-Editor 'preset-editor' $renamed
    Set-Editor 'preset-parameter-gpu-budget-input' '1.25'
    Invoke-Control 'preset-parameter-gpu-budget-set' 'Extra GPU budget, ms: Set draft value'
    [void](Get-Control 'preset-parameter-gpu-budget-value' 'Extra GPU budget, ms · Requested: 1.25 ms')
    Invoke-Control 'preset-effects-G02' 'G02'
    Invoke-Control 'preset-parameter-ao-intensity-choice-1' 'AO intensity: 0.25'
    [void](Get-Control 'preset-parameter-ao-intensity-value' 'AO intensity · Requested: 0.25')
    [void](Get-Control 'preset-draft-status' 'Saved revision: 4 · Draft field differences: 2 · Field presence changes: 0 · Absent in both v1 documents: 0')
    [void](Get-Control 'preset-draft-gpu-ms' 'Requested extra GPU budget: 1.5 ms → 1.25 ms')
    [void](Get-Control 'preset-draft-G02-intensity' 'G02 · AO intensity (0–1): 0 → 0.25')
    $typedDraftOnly=Read-Store 4
    Assert-Active $typedDraftOnly $alpha.id 4
    Assert-Profile (Profile $typedDraftOnly $alpha.id) $alphaOriginal $renamed
    Invoke-Control 'preset-save' 'Save selected'
    $v5=Wait-Revision 5
    Assert-Active $v5 $alpha.id 4
    Assert-Profile (Profile $v5 $alpha.id) $alphaOriginal $changed
    [void](Get-Control 'preset-draft-status' 'Saved revision: 5 · Draft field differences: 0 · Field presence changes: 0 · Absent in both v1 documents: 0')
    [void](Wait-Ui {param($doc) if($null -eq (Find-Id $doc 'preset-draft-gpu-ms') -and $null -eq (Find-Id $doc 'preset-draft-G02-intensity')){return $true}} 'saved revision clears draft preview rows')
    $raw5=RawPayload 5
    Invoke-Control 'preset-exports' 'Saved JSON / original JSON'
    Copy-Json 'local-current-copy' $changed
    Copy-Json 'local-original-copy' $alphaOriginal
    [void](Get-Control 'preset-effects-G02' 'G02 ✓')
    Invoke-Control 'preset-reset-effect' 'Reset effect'
    $v6=Wait-Revision 6
    Assert-Active $v6 $alpha.id 4
    $resetEffect=$changed.Replace('"intensity":0.25','"intensity":0.0')
    Assert-Profile (Profile $v6 $alpha.id) $alphaOriginal $resetEffect
    Invoke-Control 'preset-reset' 'Reset selected'
    $v7=Wait-Revision 7
    Assert-Active $v7 $alpha.id 4
    Assert-Profile (Profile $v7 $alpha.id) $alphaOriginal $renamed
    # Keep an actual different valid editor draft while adding an independent
    # copy of the saved profile. The active saved/current bytes remain exact.
    Set-Editor 'preset-editor' $changed
    Set-Editor 'preset-name' 'UIA Duplicate'
    Invoke-Control 'preset-duplicate' 'Duplicate'
    $v8=Wait-Revision 8
    $duplicate=NamedCustom $v8 'UIA Duplicate'
    if($duplicate.id -ceq $alpha.id){throw 'Duplicate reused original profile ID.'}
    Assert-Active $v8 $alpha.id 5
    $dup=$renamed.Replace('"preset_name":"UIA Renamed"','"preset_name":"UIA Duplicate"')
    Assert-Profile (Profile $v8 $alpha.id) $alphaOriginal $renamed
    Assert-Profile $duplicate $dup $dup
    $keepControl=Wait-Ui {
        param($doc)
        $keep=Find-Id $doc 'preset-keep-draft'
        $stale=Find-Id $doc 'preset-stale'
        $save=Find-Id $doc 'preset-save'
        $editor=Find-Id $doc 'preset-editor'
        foreach($node in @($keep,$stale,$save,$editor)){
            if($null -eq $node -or $node.Current.ProcessId -ne $script:process.Id){return $null}
        }
        if($keep.Current.Name -ceq 'Keep draft on unchanged profile' -and $keep.Current.IsEnabled -and
           $keep.Current.ControlType -eq [Windows.Automation.ControlType]::Button -and
           $editor.Current.ControlType -eq [Windows.Automation.ControlType]::Edit -and
           $stale.Current.Name -ceq 'Draft is stale or invalid. It remains in the editor.' -and
           !$save.Current.IsEnabled -and $editor.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq $changed){return $keep}
    } 'revision8 stale valid draft, exact unchanged-profile keep offered'
    Assert-CurrentControl $keepControl
    $keepControl.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
    [void](Wait-Ui {
        param($doc)
        $save=Find-Id $doc 'preset-save'
        $editor=Find-Id $doc 'preset-editor'
        $receipt=Find-Id $doc 'preset-local-receipt'
        if($null -ne $save -and $null -ne $editor -and $null -ne $receipt -and
           $save.Current.ProcessId -eq $script:process.Id -and $editor.Current.ProcessId -eq $script:process.Id -and
           $receipt.Current.ProcessId -eq $script:process.Id -and $save.Current.IsEnabled -and $receipt.Current.Name -ceq 'Revision: 8 · Local receipt: File synced and publication visible' -and
           $null -eq (Find-Id $doc 'preset-keep-draft') -and $null -eq (Find-Id $doc 'preset-stale') -and
           $null -eq (Find-Id $doc 'stale-action') -and
           $editor.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq $changed){return $true}
    } 'exact dirty draft explicitly kept; no implicit save or retarget')
    $kept=Read-Store 8
    Assert-Active $kept $alpha.id 5
    Assert-Profile (Profile $kept $alpha.id) $alphaOriginal $renamed
    Assert-Profile (Profile $kept $duplicate.id) $dup $dup
    Invoke-Control 'preset-use-saved' 'Review replacing draft with saved JSON'
    [void](Get-Control 'preset-replace-draft-review' 'Replace the unsaved draft with the currently saved profile? Draft changes will be lost. The file will not change.')
    $keptEditor=Get-Control 'preset-editor'
    if($keptEditor.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).Current.Value -cne $changed){throw 'Review changed the explicitly kept r8 draft.'}
    $reviewed=Read-Store 8
    Assert-Active $reviewed $alpha.id 5
    Assert-Profile (Profile $reviewed $alpha.id) $alphaOriginal $renamed
    Assert-Profile (Profile $reviewed $duplicate.id) $dup $dup
    Invoke-Control 'preset-replace-draft-confirm' 'Confirm replace draft'
    [void](Wait-Ui {param($doc) $editor=Find-Id $doc 'preset-editor'; if($null -ne $editor -and $editor.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq $renamed){return $true}} 'fixture deliberately replaces kept draft before prior selection flow')
    Invoke-Control "profile-$($duplicate.id)"
    $v9=Wait-Revision 9
    Assert-Active $v9 $duplicate.id 5
    Assert-Profile (Profile $v9 $alpha.id) $alphaOriginal $renamed
    Assert-Profile (Profile $v9 $duplicate.id) $dup $dup
    $legacy='{"schema_version":1,"preset_name":"UIA Imported","look":"natural","master_enabled":false,"quality":{"tier":"balanced","mode":"adaptive","target_extra_gpu_ms":1.5,"max_vram_mib":400}}'
    Set-Editor 'preset-editor' $legacy
    Invoke-Control 'preset-import' 'Import as new'
    $v10=Wait-Revision 10
    $imported=NamedCustom $v10 'UIA Imported'
    Assert-Active $v10 $duplicate.id 6
    if($imported.schema_version -ne 1){throw 'Import silently migrated the original schema.'}
    Assert-Profile (Profile $v10 $alpha.id) $alphaOriginal $renamed
    Assert-Profile (Profile $v10 $duplicate.id) $dup $dup
    Assert-Profile $imported $legacy $legacy
    Invoke-Control "profile-$($imported.id)"
    $v11=Wait-Revision 11
    Assert-Active $v11 $imported.id 6
    Assert-Profile (Profile $v11 $alpha.id) $alphaOriginal $renamed
    Assert-Profile (Profile $v11 $duplicate.id) $dup $dup
    Assert-Profile (Profile $v11 $imported.id) $legacy $legacy
    # The V1 raw import draft was retained from the previous profile/revision.
    # Prove the old render really is stale before the explicit same-byte rebind.
    [void](Wait-Ui {
        param($doc)
        $staleNode=Find-Id $doc 'preset-stale'
        $saveNode=Find-Id $doc 'preset-save'
        if($null -ne $staleNode -and $null -ne $saveNode -and
           $staleNode.Current.ProcessId -eq $script:process.Id -and $saveNode.Current.ProcessId -eq $script:process.Id -and
           $staleNode.Current.Name -ceq 'Draft is stale or invalid. It remains in the editor.' -and !$saveNode.Current.IsEnabled -and
           $null -eq (Find-Id $doc 'preset-keep-draft')){return $true}
    } 'revision11 stale retained draft and disabled Save')
    [void](Get-Control 'preset-draft-status' 'Draft comparison unavailable: current confirmed custom profile and valid bound draft required.')
    [void](Wait-Ui {param($doc) if($null -eq (Find-Id $doc 'preset-draft-gpu-ms') -and $null -eq (Find-Id $doc 'preset-draft-G02-intensity')){return $true}} 'stale revision has no typed preview rows')
    Invoke-Control 'preset-use-saved' 'Review replacing draft with saved JSON'
    [void](Get-Control 'preset-replace-draft-review' 'Replace the unsaved draft with the currently saved profile? Draft changes will be lost. The file will not change.')
    Assert-Disabled 'preset-save'
    Invoke-Control 'preset-replace-draft-confirm' 'Confirm replace draft'
    [void](Get-Control 'preset-draft-status' 'Saved revision: 11 · Draft field differences: 0 · Field presence changes: 0 · Absent in both v1 documents: 18')
    $preMigrate=Read-Store 11
    Assert-Active $preMigrate $imported.id 6
    Assert-Profile (Profile $preMigrate $imported.id) $legacy $legacy
    # Value alone is insufficient: it can be identical on both generations.
    # Wait for the accepted current-bound render, then invoke its exact Migrate
    # control once, not a control collected before UseSaved settled.
    $migrateControl=Wait-Ui {
        param($doc)
        $editorNode=Find-Id $doc 'preset-editor'
        $saveNode=Find-Id $doc 'preset-save'
        $migrateNode=Find-Id $doc 'preset-migrate'
        $statusNode=Find-Id $doc 'preset-status'
        $receiptNode=Find-Id $doc 'preset-local-receipt'
        foreach($node in @($editorNode,$saveNode,$migrateNode,$statusNode,$receiptNode)){
            if($null -eq $node -or $node.Current.ProcessId -ne $script:process.Id){return $null}
        }
        if($null -ne (Find-Id $doc 'preset-stale') -or $null -ne (Find-Id $doc 'stale-action') -or
           !$saveNode.Current.IsEnabled -or !$migrateNode.Current.IsEnabled -or
           $saveNode.Current.Name -cne 'Save selected' -or $migrateNode.Current.Name -cne 'Migrate selected' -or
           $statusNode.Current.Name -cne 'Local revision saved' -or
           $receiptNode.Current.Name -cne 'Revision: 11 · Local receipt: File synced and publication visible' -or
           $editorNode.Current.ControlType -ne [Windows.Automation.ControlType]::Edit -or
           $migrateNode.Current.ControlType -ne [Windows.Automation.ControlType]::Button){return $null}
        $valuePattern=$editorNode.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern)
        if(!$valuePattern.Current.IsReadOnly -and $valuePattern.Current.Value -ceq $legacy){return $migrateNode}
    } 'revision11 current bound saved draft and fresh enabled Migrate'
    Assert-CurrentControl $migrateControl
    $migrateControl.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
    $v12=Wait-Revision 12
    Assert-Active $v12 $imported.id 6
    $migrated=$natural.Replace('"preset_name":"Natural"','"preset_name":"UIA Imported"')
    Assert-Profile (Profile $v12 $alpha.id) $alphaOriginal $renamed
    Assert-Profile (Profile $v12 $duplicate.id) $dup $dup
    Assert-Profile (Profile $v12 $imported.id) $legacy $migrated
    Set-Editor 'preset-revision' '5'
    Invoke-Control 'preset-preview-revision' 'Preview revision (read only)'
    Invoke-Control 'preset-rollback-cancel' 'Cancel restore'
    [void](Get-Control 'history-preview-status' 'Restore canceled. Nothing written.')
    [void](Read-Store 12)
    Invoke-Control 'preset-preview-revision' 'Preview revision (read only)'
    Invoke-Control 'preset-rollback' 'Confirm restore as a new separate revision'
    $v13=Wait-Revision 13
    Assert-Active $v13 $alpha.id 4
    Assert-Profile (Profile $v13 $alpha.id) $alphaOriginal $changed
    if((RawPayload 13) -cne $raw5){throw 'Rollback did not publish the exact historical payload as new revision.'}
    # Actual recovery read and export: no new revision and no mutation.
    Invoke-Control 'preset-recovery' 'Read last valid copy'
    [void](Wait-Ui {param($doc) $s=Find-Id $doc 'preset-status';if($null -ne $s -and $s.Current.Name -ceq 'Last valid local copy (read only)'){return $true}} 'read-only recovery')
    Copy-Json 'recovery-current-copy' $changed
    Copy-Json 'recovery-original-copy' $alphaOriginal
    $recoveryView=Read-Store 13
    if($recoveryView.active_profile -cne $alpha.id -or @($recoveryView.profiles).Count -ne 4){throw 'Read-only recovery changed persisted catalogue.'}
    foreach($old in $script:builtins){Assert-Profile (Profile $recoveryView $old.id) $old.original_json $old.current_json}
    Assert-Profile (Profile $recoveryView $alpha.id) $alphaOriginal $changed
    $recoverySelected=Get-Control "recovery-$($alpha.id)"
    if($recoverySelected.Current.IsEnabled -or !$recoverySelected.Current.Name.Contains(' ✓')){throw 'Wrong selected read-only recovery profile.'}
    Invoke-Control 'preset-open' 'Open / initialize'
    $final=Wait-Revision 13 'Local revision loaded'
    Assert-Active $final $alpha.id 4
    Assert-Profile (Profile $final $alpha.id) $alphaOriginal $changed
    # Entire original r1–13 flow and raw13==raw5 already proved. Exercise
    # a distinct non-selected saved built-in, not Natural/Create or Alpha's draft.
    $source=Profile $final 'builtin:cinematic'
    if(!$source.builtin -or $source.id -ceq $alpha.id -or $source.name -cne 'Cinematic'){throw 'Expected exact inactive Cinematic source.'}
    $name='UIA Inactive Copy'
    $expectedCopy=$source.current_json.Replace('"preset_name":"Cinematic"','"preset_name":"UIA Inactive Copy"')
    $naturalCopy=$natural.Replace('"preset_name":"Natural"','"preset_name":"UIA Inactive Copy"')
    $activeCopy=$changed.Replace('"preset_name":"UIA Renamed"','"preset_name":"UIA Inactive Copy"')
    $dirty=$changed.Replace('"target_extra_gpu_ms":1.25','"target_extra_gpu_ms":1.0')
    $dirtyCopy=$dirty.Replace('"preset_name":"UIA Renamed"','"preset_name":"UIA Inactive Copy"')
    if($expectedCopy -ceq $source.current_json -or $expectedCopy -ceq $naturalCopy -or
       $expectedCopy -ceq $activeCopy -or $expectedCopy -ceq $dirtyCopy -or $dirty -ceq $changed){
        throw 'Inactive duplicate fixture would not distinguish source from active, draft or Natural.'
    }
    Set-Editor 'preset-editor' $dirty
    Set-Editor 'preset-name' $name
    Invoke-Control "preset-duplicate-saved-$($source.id)" "Duplicate saved: $($source.name) · v$($source.schema_version) · built-in"
    $v14=Wait-Revision 14
    $inactiveCopy=NamedCustom $v14 $name
    if(@($final.profiles|Where-Object id -CEQ $inactiveCopy.id).Count -ne 0){throw 'Inactive duplicate reused an existing ID.'}
    Assert-Active $v14 $alpha.id 5
    Assert-Profile $inactiveCopy $expectedCopy $expectedCopy
    if($inactiveCopy.schema_version -ne $source.schema_version){throw 'Inactive duplicate silently changed schema.'}
    foreach($old in @($final.profiles)){
        $same=Profile $v14 $old.id
        if($same.name -cne $old.name -or $same.schema_version -ne $old.schema_version -or $same.builtin -ne $old.builtin){throw 'Inactive duplicate changed a prior row.'}
        Assert-Profile $same $old.original_json $old.current_json
    }
    [void](Wait-Ui {
        param($doc)
        $stale=Find-Id $doc 'preset-stale'
        $save=Find-Id $doc 'preset-save'
        $editor=Find-Id $doc 'preset-editor'
        foreach($node in @($stale,$save,$editor)){
            if($null -eq $node -or $node.Current.ProcessId -ne $script:process.Id){return $null}
        }
        if($stale.Current.Name -ceq 'Draft is stale or invalid. It remains in the editor.' -and !$save.Current.IsEnabled -and
           $editor.Current.ControlType -eq [Windows.Automation.ControlType]::Edit -and
           $editor.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq $dirty -and
           $null -eq (Find-Id $doc 'stale-action')){return $true}
    } 'r14 inactive saved duplicate, exact active dirty draft unchanged and Save remains stale')
    [void](Read-Store 14)
    if((Get-FileHash -LiteralPath $manager.FullName -Algorithm SHA256).Hash -cne $managerSha -or
       (Get-FileHash -LiteralPath $inspector.FullName -Algorithm SHA256).Hash -cne $inspectorSha){throw 'Fixture executable changed.'}
    $script:successful=$true
    Write-Output 'PASS actual native local catalogue UIA: 13 contiguous immutable stage/final pairs, create/select/rename/invalid-save refusal/save/copy/reset-effect/reset/duplicate/import-v1/migrate/rollback exact raw payload/read-only recovery/reopen, offline same HWND; no peer/game action. Explicit unchanged-profile dirty draft rebind at r8, no new revision. Plus exact r14 inactive Cinematic saved duplicate, new ID and original=current, active/editor and previous records retained. Read-only r4 selection name/category filter, active pinned, clear restores view and exact draft/raw/clipboard.'
    Write-Output 'PASS actual native dirty-draft replacement: invalid raw cancel at r4; stale exact same-byte confirm/rebind at r11, no extra revision.'
}catch{
    $smokeFailed=$true
    Show-GgeUiaStartupLog $startupLog
    throw
}finally{
    try{
        Stop-GgeUiaProcess $script:process $manager.FullName
        Remove-GgeUiaStartupLog $startupLog
        if($script:successful){
            # Reopen the exact existing store after the Manager is gone: every
            # old native ID/link count and raw hash must still match before deletion.
            $post=Read-Store 14 -AfterExit
            if($post.active_profile -cne $alpha.id -or @($post.profiles).Count -ne 5){throw 'Unexpected persisted catalogue after Manager exit.'}
            foreach($old in @($final.profiles)){
                $same=Profile $post $old.id
                if($same.name -cne $old.name -or $same.schema_version -ne $old.schema_version -or $same.builtin -ne $old.builtin){throw 'Prior profile row changed after exit.'}
                Assert-Profile $same $old.original_json $old.current_json
            }
            $postCopy=Profile $post $inactiveCopy.id
            if($postCopy.name -cne $name -or $postCopy.builtin -or $postCopy.schema_version -ne $source.schema_version){throw 'Inactive duplicate identity changed after exit.'}
            Assert-Profile $postCopy $expectedCopy $expectedCopy
            $confirmed=ExactFiles 14
            if($confirmed.Count -ne $script:knownFiles.Count){throw 'Unexpected fixture after Manager exit; preserve.'}
            # Only exact known, individually verified files, no recursive cleanup.
            foreach($path in $script:knownFiles.Keys){[IO.File]::Delete($path)}
            [IO.Directory]::Delete($history,$false)
            [IO.Directory]::Delete($app,$false)
            if(Test-Path -LiteralPath $app){throw 'Fixture directory cleanup not proven.'}
            Write-Output 'PASS exact own hosted fixture cleanup, fixed profile directory absent again.'
        }elseif(Test-Path -LiteralPath $app){
            Write-Warning 'Incomplete native UIA fixture preserved on disposable runner; no deletion of unproven data.'
        }
    }catch{
        if(!$smokeFailed){throw}
        Write-Warning "Owned local preset cleanup refused: $($_.Exception.GetType().FullName). Original proof failure retained."
    }finally{
        if($null -eq $clipBefore){Set-Clipboard -Value ''}else{Set-Clipboard -Value $clipBefore}
    }
}
