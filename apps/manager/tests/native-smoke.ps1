# Run in a signed-in Windows desktop session against a locally built release EXE.
param([Parameter(Mandatory=$true)][string]$Exe, [switch]$ExerciseLanguage)
$ErrorActionPreference = 'Stop'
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
    $all = [Windows.Automation.Condition]::TrueCondition
    $stop = (Get-Date).AddSeconds(25)
    do {
        Start-Sleep -Milliseconds 180
        if ($process.HasExited) { throw 'Manager exited before native status was rendered.' }
        $window = [Windows.Automation.AutomationElement]::RootElement.FindFirst($children,$owner)
        if ($null -eq $window) {continue}
        $nodes = $window.FindAll($desc,$all)
        $words = @($nodes | ForEach-Object {$_.Current.Name})
        if ($words -contains $version -and $words -contains 'Движок не подключён') {break}
    } while ((Get-Date) -lt $stop)
    if ($words -notcontains $version -or $words -notcontains 'Движок не подключён') {throw 'Native command receipt not established.'}
    if ($ExerciseLanguage) {
        # Some hidden or noninteractive WebView2 sessions expose a read-only accessibility tree
        # but do not deliver Invoke. Do not steal focus or send global keyboard input.
        $name = New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::NameProperty,'Switch to English')
        $kind = New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::ControlTypeProperty,[Windows.Automation.ControlType]::Button)
        $toggle = $window.FindFirst($desc,(New-Object Windows.Automation.AndCondition($name,$kind)))
        if ($null -eq $toggle) {throw 'Named language button not exposed by native WebView.'}
        $toggle.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
        $stop = (Get-Date).AddSeconds(8)
        do {
            Start-Sleep -Milliseconds 150
            $window = [Windows.Automation.AutomationElement]::RootElement.FindFirst($children,$owner)
            $en = @($window.FindAll($desc,$all) | ForEach-Object {$_.Current.Name})
        } while (($en -notcontains 'Engine disconnected' -or $en -notcontains $version) -and (Get-Date) -lt $stop)
        if ($en -notcontains 'Engine disconnected' -or $en -notcontains $version) {throw 'Native UIA did not deliver the language action in this desktop session.'}
        Write-Output 'PASS native accessibility action: English state and same version.'
    }
    Write-Output "PASS native launch, disconnected receipt and actual manager version; exe SHA256 $sha"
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
