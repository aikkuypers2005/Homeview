# Runs one Pi bench through scripts/pi.ps1, waiting for the shared lock to come free first.
# Each try that finds the Pi locked by someone else waits and tries again, up to -WaitMinutes.
#
# Usage (Windows PowerShell 5.1), from the root of a working copy:
#   powershell -File scripts\bench\pi-bench.ps1 -Holder measure -Branch perf/measure `
#       -ArgLine '--bench bench.txt --repeat 2' [-SetEnv K=V] [-TimeLimit 480] [-WaitMinutes 20]
# Afterwards it prints scripts\bench\pi-summary.ps1 for the run folder it made.
param(
    [Parameter(Mandatory = $true)][string]$Holder,
    [string]$Branch = '',
    [string]$Program = 'installed',
    [Parameter(Mandatory = $true)][string]$ArgLine,
    [string[]]$SetEnv = @(),
    [int]$TimeLimit = 480,
    [int]$WaitMinutes = 20
)
$ErrorActionPreference = 'Continue'
$root = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
$pi = Join-Path $root 'scripts\pi.ps1'
$deadline = (Get-Date).AddMinutes($WaitMinutes)
$runs = Join-Path $root 'target\pi'
$before = @()
if (Test-Path $runs) { $before = @(Get-ChildItem $runs -Directory | ForEach-Object Name) }

while ($true) {
    $argsList = @('-NoProfile', '-File', $pi, 'bench', '-Holder', $Holder, '-TimeLimit', $TimeLimit, '-ArgLine', $ArgLine)
    if ($Branch) { $argsList += @('-Branch', $Branch) } else { $argsList += @('-Program', $Program) }
    foreach ($e in $SetEnv) { $argsList += @('-SetEnv', $e) }
    $output = & powershell @argsList 2>&1 | ForEach-Object { "$_" }
    $output | ForEach-Object { Write-Output $_ }
    $locked = @($output | Where-Object { $_ -match 'is locked by' }).Count -gt 0
    if (-not $locked) { break }
    if ((Get-Date) -gt $deadline) { Write-Output "gave up waiting for the lock"; exit 4 }
    Write-Output "locked; trying again in 20 s"
    Start-Sleep -Seconds 20
}

$new = @(Get-ChildItem $runs -Directory | Where-Object { $before -notcontains $_.Name -and $_.Name -ne 'builds' } |
         Sort-Object LastWriteTime | Select-Object -Last 1)
if ($new.Count -gt 0) {
    & powershell -NoProfile -File (Join-Path $PSScriptRoot 'pi-summary.ps1') -Run $new[0].FullName -Json
}
