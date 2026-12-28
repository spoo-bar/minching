# Runs the control-minchu commands of the feature files, in order, exactly as they are written.
# Usage: .\replay.ps1 search   or   .\replay.ps1   for every feature
param([string[]]$Features)
$ErrorActionPreference = 'Stop'
Set-Alias control-minchu (Join-Path $PSScriptRoot 'control-minchu.ps1')
$folder = Join-Path $PSScriptRoot 'features'
if (-not $Features) {
    $Features = Get-ChildItem $folder -Filter *.md | Where-Object Name -ne 'README.md' | ForEach-Object BaseName
}
$results = foreach ($feature in $Features) {
    $text = [IO.File]::ReadAllText((Join-Path $folder "$feature.md"))
    $driving = ($text -split '(?m)^## ' | Where-Object { $_.StartsWith('Driving it') })
    $commands = [regex]::Matches($driving, '`(control-minchu [^`]+)`') | ForEach-Object { $_.Groups[1].Value }
    if (-not $commands) { throw "$feature.md has no commands" }
    Write-Host "== $feature"
    $result = 'ok  '
    try {
        foreach ($line in $commands) {
            Write-Host "> $line"
            Invoke-Expression $line | Out-Host
        }
    } catch {
        Write-Host "FAIL $_"
        $result = 'FAIL'
        # What was on the screen, for whoever looks into it.
        try { control-minchu shot failure | Out-Host } catch { Write-Host "no picture: $_" }
    } finally {
        control-minchu clean | Out-Host
    }
    "$result $feature"
}
Write-Host '== Results'
$results | ForEach-Object { Write-Host $_ }
if ($results -match '^FAIL') { exit 1 }
