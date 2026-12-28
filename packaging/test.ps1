# Installs what build.ps1 made, starts it and removes it again. It changes the certificate
# store and installs apps, so it runs only on a CI machine.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-Location (Split-Path $PSScriptRoot)
if (-not $env:CI) { throw 'This runs only in CI' }

function Wait-Until($what, [scriptblock]$condition) {
    foreach ($attempt in 1..300) {
        if (& $condition) { return }
        Start-Sleep -Milliseconds 100
    }
    throw "Timed out waiting until $what"
}

function Wait-Window {
    Wait-Until 'Minching shows its window' {
        Get-Process minching -ErrorAction SilentlyContinue | Where-Object MainWindowHandle -ne 0
    }
    Get-Process minching
}

function Invoke-Setup($exe, $arguments) {
    $setup = Start-Process $exe $arguments -PassThru
    if (-not $setup.WaitForExit(120000)) { throw "$exe did not finish" }
    if ($setup.ExitCode -ne 0) { throw "$exe failed with $($setup.ExitCode)" }
}

$silent = '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART'
$installed = "$env:LOCALAPPDATA\Programs\Minching"

Write-Host 'Installer: install and start'
Invoke-Setup dist\Minching-Setup.exe $silent
Start-Process "$installed\minching.exe"
$first = Wait-Window

Write-Host 'Installer: update while Minching runs'
Invoke-Setup dist\Minching-Setup.exe $silent
Wait-Until 'the update closes Minching' { $first.HasExited }

Write-Host 'Installer: uninstall while Minching runs in the tray'
Start-Process "$installed\minching.exe"
$second = Wait-Window
Start-Sleep -Seconds 2
$second.CloseMainWindow() | Out-Null
Start-Sleep -Seconds 2
if ($second.HasExited) { throw 'Closing the window ended Minching' }
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$command = (Get-ItemProperty $run).Minching
if ($command -ne "`"$installed\minching.exe`" --tray") { throw "Windows would start $command" }
$class = 'HKCU:\Software\Classes\Minching.md'
$command = (Get-Item "$class\shell\open\command").GetValue('')
if ($command -ne "`"$installed\minching.exe`" `"%1`"") { throw "A double click would start $command" }
$version = (Get-Item "$installed\minching.exe").VersionInfo
if ($version.FileDescription -ne 'Minching') { throw "The exe is called $($version.FileDescription)" }
Add-Type -Namespace Native -Name Shell -MemberDefinition @'
[DllImport("shlwapi.dll", CharSet = CharSet.Unicode)]
public static extern int AssocQueryStringW(int flags, int what, string type, string extra, System.Text.StringBuilder text, ref uint size);
'@
# The name in "Open with". Windows may have kept the file name from an older version.
$names = 'HKCU:\Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache'
foreach ($kept in $null, 'minching.exe') {
    if ($kept) {
        if (-not (Test-Path $names)) { New-Item $names -Force | Out-Null }
        Set-ItemProperty $names "$installed\minching.exe.FriendlyAppName" $kept
    }
    $size = [uint32]260
    $name = [System.Text.StringBuilder]::new(260)
    $result = [Native.Shell]::AssocQueryStringW(0, 4, 'Minching.md', $null, $name, [ref]$size)
    Write-Host "Open with shows: $name (kept: $kept, result $result)"
    if ("$name" -ne 'Minching') { throw "Open with would show $name" }
}
Invoke-Setup "$installed\unins000.exe" $silent
Wait-Until 'the exe is gone' { -not (Test-Path "$installed\minching.exe") }
if ((Get-Item $run).Property -contains 'Minching') { throw 'Windows would still start Minching' }
if (Test-Path $class) { throw 'Windows would still offer Minching for Markdown files' }

Write-Host 'Chocolatey: install for everyone, start and uninstall'
# The release does not exist yet, so a copy of the package takes the installer from dist.
$copy = 'target\choco-test'
if (Test-Path $copy) { Remove-Item -Recurse -Force $copy }
Copy-Item -Recurse target\choco $copy
$script = "$copy\tools\chocolateyinstall.ps1"
$setupPath = (Resolve-Path dist\Minching-Setup.exe).Path
(Get-Content -Raw $script) -replace 'https://[^'']+', $setupPath | Set-Content $script
$version = (Get-ChildItem dist\minching.*.nupkg).BaseName -replace '^minching\.'
choco pack "$copy\minching.nuspec" --version $version --output-directory $copy
choco install minching --source (Resolve-Path $copy).Path --yes --no-progress
Start-Process "$env:ProgramFiles\Minching\minching.exe"
$process = Wait-Window
Stop-Process -Id $process.Id
$process.WaitForExit()
choco uninstall minching --yes
Wait-Until 'Chocolatey removed the exe' { -not (Test-Path "$env:ProgramFiles\Minching\minching.exe") }

# Not every runner image has winget.
if (Get-Command winget -ErrorAction SilentlyContinue) {
    Write-Host 'winget: validate the manifest'
    winget validate --manifest dist\winget
} else {
    Write-Host '::warning::winget is not installed, so the manifest was not validated'
}

Write-Host 'MSIX: sign with a throwaway certificate, install and start'
$manifest = [xml](Get-Content -Raw target\msix\AppxManifest.xml)
$publisher = $manifest.Package.Identity.Publisher
$certificate = New-SelfSignedCertificate -Type CodeSigningCert -Subject $publisher `
    -CertStoreLocation Cert:\CurrentUser\My
Export-Certificate -Cert $certificate -FilePath target\test.cer | Out-Null
Import-Certificate -FilePath target\test.cer -CertStoreLocation Cert:\LocalMachine\TrustedPeople | Out-Null
$signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\signtool.exe" |
    Sort-Object { [version]$_.Directory.Parent.Name } | Select-Object -Last 1
# A copy, so that the package for the Store stays unsigned.
Copy-Item dist\Minching.msix target\test.msix
& $signtool.FullName sign /fd SHA256 /sha1 $certificate.Thumbprint target\test.msix
Add-AppxPackage target\test.msix
$package = Get-AppxPackage $manifest.Package.Identity.Name
Start-Process "shell:AppsFolder\$($package.PackageFamilyName)!Minching"
$process = Wait-Window
if (-not $process.Path.StartsWith($package.InstallLocation)) { throw "Started $($process.Path)" }
Stop-Process -Id $process.Id
Remove-AppxPackage $package.PackageFullName
