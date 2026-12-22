# Builds dist\Minching-Setup.exe and dist\Minching.msix from the release build.
# Needs Inno Setup 6 and the Windows SDK. Run `cargo build --locked --release` first.
#
# The three MSIX_* variables are the identity that Partner Center gives the app. Without them
# the package gets a development identity, which the Store rejects.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-Location (Split-Path $PSScriptRoot)

$version = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).packages[0].version
if ($version -notmatch '^(\d+)\.(\d+)\.(\d+)$') { throw "Version $version is not major.minor.patch" }
# The Store rejects a version that starts with 0 and keeps the fourth number for itself.
$storeVersion = "$([int]$Matches[1] + 1).$($Matches[2]).$($Matches[3]).0"
$exe = (Resolve-Path target\release\minching.exe).Path

New-Item -ItemType Directory -Force dist | Out-Null

$iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
& $iscc /Qp "/DVersion=$version" "/DExe=$exe" packaging\installer\minching.iss

$sdk = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\makeappx.exe" |
    Sort-Object { [version]$_.Directory.Parent.Name } | Select-Object -Last 1
if (-not $sdk) { throw 'The Windows SDK is not installed' }
$tools = $sdk.Directory.FullName

$layout = 'target\msix'
if (Test-Path $layout) { Remove-Item -Recurse -Force $layout }
New-Item -ItemType Directory $layout | Out-Null
Copy-Item $exe, assets\OFL.txt $layout
Copy-Item LICENSE "$layout\LICENSE.txt"
Copy-Item -Recurse packaging\msix\Assets $layout

function Get-Setting($value, $default) {
    [Security.SecurityElement]::Escape($(if ($value) { $value } else { $default }))
}
$manifest = (Get-Content -Raw packaging\msix\AppxManifest.xml).
    Replace('@IDENTITY_NAME@', (Get-Setting $env:MSIX_IDENTITY_NAME 'Minching.Dev')).
    Replace('@PUBLISHER@', (Get-Setting $env:MSIX_PUBLISHER 'CN=Minching Dev')).
    Replace('@PUBLISHER_NAME@', (Get-Setting $env:MSIX_PUBLISHER_NAME 'Minching Dev')).
    Replace('@VERSION@', $storeVersion)
Set-Content "$layout\AppxManifest.xml" $manifest -Encoding utf8

# resources.pri lets Windows pick the logo that fits the size and scale.
& "$tools\makepri.exe" createconfig /cf target\priconfig.xml /dq en-US /o
& "$tools\makepri.exe" new /pr $layout /cf target\priconfig.xml /mn "$layout\AppxManifest.xml" /of "$layout\resources.pri" /o
& "$tools\makeappx.exe" pack /d $layout /p dist\Minching.msix /o
