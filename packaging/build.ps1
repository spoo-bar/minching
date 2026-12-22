# Builds everything that is published, from the release build, into dist: Minching-Setup.exe,
# Minching.msix for the Microsoft Store, the winget manifest and the Chocolatey package.
# Needs Inno Setup 6, the Windows SDK and Chocolatey. Run `cargo build --locked --release` first.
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

# winget and Chocolatey download the installer from the release of this version and check its hash.
$url = "https://github.com/spoo-bar/minching/releases/download/v$version/Minching-Setup.exe"
$hash = (Get-FileHash dist\Minching-Setup.exe -Algorithm SHA256).Hash

function Expand-Template($source, $target) {
    $text = (Get-Content -Raw $source).
        Replace('@VERSION@', $version).
        Replace('@URL@', $url).
        Replace('@SHA256@', $hash)
    Set-Content $target $text -Encoding utf8
}

foreach ($folder in 'dist\winget', 'target\choco') {
    if (Test-Path $folder) { Remove-Item -Recurse -Force $folder }
}
New-Item -ItemType Directory dist\winget, target\choco\tools | Out-Null
foreach ($file in Get-ChildItem packaging\winget\*.yaml) {
    Expand-Template $file.FullName "dist\winget\$($file.Name)"
}
Copy-Item packaging\chocolatey\minching.nuspec target\choco
Expand-Template packaging\chocolatey\chocolateyinstall.ps1 target\choco\tools\chocolateyinstall.ps1
choco pack target\choco\minching.nuspec --version $version --output-directory dist

