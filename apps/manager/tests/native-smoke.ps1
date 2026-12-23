# Run in a signed-in Windows desktop session against a locally built release EXE.
[CmdletBinding(DefaultParameterSetName='Run')]
param(
    [Parameter(Mandatory,ParameterSetName='Run')][string]$Exe,
    [Parameter(ParameterSetName='Run')][switch]$ExerciseLanguage,
    [Parameter(Mandatory,ParameterSetName='Test')][switch]$ObserverSelfTest
)
$ErrorActionPreference = 'Stop'

# Each set belongs to exactly one top-level HWND under the launched PID. Never
# combine the version from one root with the disconnected state from another.
function Select-ReceiptRoot($sets, [string]$expectedVersion, [string]$offline) {
    for ($i=0; $i -lt $sets.Count; $i++) {
        if ($sets[$i].Known -ccontains $expectedVersion -and $sets[$i].Known -ccontains $offline) {return $i}
    }
    return -1
}
if ($ObserverSelfTest) {
    $v='1.2.3'; $offline='Движок не подключён'
    $split=@([pscustomobject]@{Known=@($v)},[pscustomobject]@{Known=@($offline)})
    if ((Select-ReceiptRoot $split $v $offline) -ne -1) {throw 'split roots must not satisfy the gate'}
    $good=@([pscustomobject]@{Known=@('Веб-предпросмотр')},[pscustomobject]@{Known=@($v,$offline)})
    if ((Select-ReceiptRoot $good $v $offline) -ne 1) {throw 'valid receipt in later owned root was missed'}
    if ((Select-ReceiptRoot $good '2.0.0' $offline) -ne -1) {throw 'wrong version'}
    if ((Select-ReceiptRoot $good $v 'Engine disconnected') -ne -1) {throw 'unexpected initial locale'}
    Write-Output 'PASS observer only: split roots, later root, wrong version and locale. No native launch.'
    return
}
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$binary = Get-Item -LiteralPath $Exe
if ($binary.Name -ne 'gge-manager.exe') { throw 'Expected the GGE Manager release binary.' }
$sha = (Get-FileHash -LiteralPath $binary.FullName -Algorithm SHA256).Hash
$temp = [IO.Path]::GetFullPath([IO.Path]::GetTempPath())
$profile = Join-Path $temp ('gge-manager-smoke-' + [guid]::NewGuid().ToString('N'))
if (Test-Path -LiteralPath $profile) { throw 'Smoke profile already exists.' }
[IO.Directory]::CreateDirectory($profile) | Out-Null
$version = (Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot '../package.json') | ConvertFrom-Json).version
$previous = $env:WEBVIEW2_USER_DATA_FOLDER
$env:WEBVIEW2_USER_DATA_FOLDER = $profile
$process = $null
try {
    $process = Start-Process -FilePath $binary.FullName -PassThru -WindowStyle Hidden
    $owner = New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::ProcessIdProperty,$process.Id)
    $children = [Windows.Automation.TreeScope]::Children
    $desc = [Windows.Automation.TreeScope]::Descendants
    $markers=[ordered]@{
        expectedVersion=$version; disconnectedRU='Движок не подключён'; disconnectedEN='Engine disconnected'
        previewRU='Веб-предпросмотр'; previewEN='Web preview'; errorRU='Нет ответа от менеджера'; errorEN='Manager did not respond'
        checkingRU='Читаем статус менеджера…'; checkingEN='Reading manager status…'
    }
    $conditions=[Windows.Automation.Condition[]]@($markers.Values | ForEach-Object {
        [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::NameProperty,$_)
    })
    $known=[Windows.Automation.OrCondition]::new($conditions)
    $document=[Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ControlTypeProperty,[Windows.Automation.ControlType]::Document)
    $seen=[Collections.Generic.HashSet[string]]::new()
    $diag=@{MaxRoots=0;Document=$false;Transient=0;Polls=0;ReceiptRoot=0}
    function Read-OwnedRoots {
        # Only enumerate top-level elements with the exact child PID. Read names only
        # of known fixed UI markers, not arbitrary headings, fields or unowned windows.
        $roots=[Windows.Automation.AutomationElement]::RootElement.FindAll($children,$owner)
        $diag.MaxRoots=[Math]::Max([int]$diag.MaxRoots,$roots.Count)
        $diag.Polls++
        if($roots.Count -gt 32){throw 'Unexpected number of owned UIA roots.'}
        foreach($w in $roots){
            try {
                if(!$diag.Document -and $null -ne $w.FindFirst($desc,$document)){$diag.Document=$true}
                $matches=$w.FindAll($desc,$known)
                $labels=@($matches | ForEach-Object {$_.Current.Name})
                foreach($label in $markers.Keys){if($labels -ccontains $markers[$label]){[void]$seen.Add($label)}}
                [pscustomobject]@{Root=$w;Known=$labels}
            } catch [Windows.Automation.ElementNotAvailableException] { $diag.Transient++ }
        }
    }
    function Wait-Receipt([string]$offline,[int]$seconds){
        $timer=[Diagnostics.Stopwatch]::StartNew()
        do {
            if ($process.HasExited) {throw 'Manager exited before native status was rendered.'}
            $sets=@(Read-OwnedRoots)
            $idx=Select-ReceiptRoot $sets $version $offline
            if($idx -ge 0){$diag.ReceiptRoot=$idx+1;return $sets[$idx].Root}
            Start-Sleep -Milliseconds 180
        } while($timer.Elapsed.TotalSeconds -lt $seconds)
        $phases=(($seen | Sort-Object) -join ',');if(!$phases){$phases='none'}
        throw "Native command receipt not established; elapsedMs=$($timer.ElapsedMilliseconds) polls=$($diag.Polls) maxOwnedRoots=$($diag.MaxRoots) documentSeen=$($diag.Document) staleElements=$($diag.Transient) knownMarkers=$phases (both required in same root)."
    }
    $window=Wait-Receipt 'Движок не подключён' 25
    if ($ExerciseLanguage) {
        # Some hidden or noninteractive WebView2 sessions expose a read-only accessibility tree
        # but do not deliver Invoke. Do not steal focus or send global keyboard input.
        $name = New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::NameProperty,'Switch to English')
        $kind = New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::ControlTypeProperty,[Windows.Automation.ControlType]::Button)
        $toggle = $window.FindFirst($desc,(New-Object Windows.Automation.AndCondition($name,$kind)))
        if ($null -eq $toggle) {throw 'Named language button not exposed by native WebView.'}
        $toggle.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
        [void](Wait-Receipt 'Engine disconnected' 8)
        Write-Output 'PASS native accessibility action: English state and same version.'
    }
    Write-Output "PASS native launch, disconnected receipt and actual manager version; maxOwnedRoots=$($diag.MaxRoots) receiptRoot=$($diag.ReceiptRoot) documentSeen=$($diag.Document) polls=$($diag.Polls) exe SHA256 $sha"
} finally {
    $env:WEBVIEW2_USER_DATA_FOLDER = $previous
    if ($null -ne $process -and !$process.HasExited -and $process.MainModule.FileName -eq $binary.FullName) {
        Stop-Process -Id $process.Id
        $process.WaitForExit(5000) | Out-Null
    }
    # The only removable root is the unique temp directory created above by this test.
    $actual = (Get-Item -LiteralPath $profile -ErrorAction SilentlyContinue)
    if ($null -ne $actual -and $actual.FullName -eq $profile -and $actual.Parent.FullName -eq $temp.TrimEnd('\') -and ($actual.Attributes -band [IO.FileAttributes]::ReparsePoint) -eq 0) {
        for ($i=0; $i -lt 6; $i++) {
            try {Remove-Item -LiteralPath $actual.FullName -Recurse -Force -ErrorAction Stop;break}
            catch {if ($i -eq 5) {Write-Warning 'Temporary WebView profile was busy and was left in place.'};Start-Sleep -Milliseconds 300}
        }
    }
}
