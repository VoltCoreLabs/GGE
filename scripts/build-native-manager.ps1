# Build only; never launches or installs any artifact. Capture actual Cargo
# release event and exact renderer/Manager/SDK hashes for the Setup build.
[CmdletBinding()]
param()
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
if(![OperatingSystem]::IsWindows() -or [Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne [Runtime.InteropServices.Architecture]::X64){throw 'Genuine Windows x64 build host required.'}
. (Join-Path $PSScriptRoot 'native-sdk-tools.ps1')
& (Join-Path $PSScriptRoot 'native-sdk-tools.test.ps1')
if(Test-Path Env:GPUI_SHADERS_DIR){throw 'Precompiled GPUI shader override forbidden.'}
$fxc=Get-GgeSdkTool 'fxc.exe'
$root=(Get-Item -LiteralPath (Join-Path $PSScriptRoot '..')).FullName
$target=Join-Path $root 'target'
$release=Join-Path $target 'x86_64-pc-windows-msvc/release'
$previous=[Environment]::GetEnvironmentVariable('GPUI_FXC_PATH','Process')
Push-Location -LiteralPath $root
try {
    [Environment]::SetEnvironmentVariable('GPUI_FXC_PATH',$fxc.FullName,'Process')
    $receipt=Invoke-GgeNativeReleaseBuild -Package 'gge-manager' -TargetDirectory $target -Fxc $fxc
    Write-GgeManagerEvidence $receipt $release $fxc
} finally {
    [Environment]::SetEnvironmentVariable('GPUI_FXC_PATH',$previous,'Process')
    Pop-Location
}
