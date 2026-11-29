# Summarises one Pi bench run folder made by `scripts/pi.ps1 bench`: what the program cannot
# see (graphics chip load, CPU, temperature, throttling, power) next to its own table.
#
# Usage (Windows PowerShell 5.1):
#   powershell -File scripts\bench\pi-summary.ps1 -Run target\pi\<id>
# Prints a short text block; with -Json writes <run>\pi-summary.json too.
param(
    [Parameter(Mandatory = $true)][string]$Run,
    [switch]$Json
)
$ErrorActionPreference = 'Stop'

function Read-KeyValues([string]$path) {
    $map = @{}
    if (Test-Path $path) {
        foreach ($line in Get-Content $path) {
            $i = $line.IndexOf('=')
            if ($i -gt 0) { $map[$line.Substring(0, $i)] = $line.Substring($i + 1).Trim() }
        }
    }
    return $map
}

$before = Read-KeyValues (Join-Path $Run 'before.txt')
$after = Read-KeyValues (Join-Path $Run 'after.txt')
$result = Read-KeyValues (Join-Path $Run 'result.txt')
$rows = @(Import-Csv -Delimiter "`t" (Join-Path $Run 'samples.tsv'))

# Only the seconds in which the program was running count: those have its CPU ticks.
$intervals = @()
for ($i = 1; $i -lt $rows.Count; $i++) {
    $a = $rows[$i - 1]; $b = $rows[$i]
    if (-not $a.homeview_utime_ticks -or -not $b.homeview_utime_ticks) { continue }
    $dt = ([double]$b.gpu_ts_ns - [double]$a.gpu_ts_ns) / 1e9
    if ($dt -le 0) { continue }
    $ticks = [double]$b.homeview_utime_ticks + [double]$b.homeview_stime_ticks -
             [double]$a.homeview_utime_ticks - [double]$a.homeview_stime_ticks
    $cage = 0.0
    if ($a.cage_utime_ticks -and $b.cage_utime_ticks) {
        $cage = [double]$b.cage_utime_ticks + [double]$b.cage_stime_ticks -
                [double]$a.cage_utime_ticks - [double]$a.cage_stime_ticks
    }
    $intervals += [pscustomobject]@{
        secs          = $dt
        render_busy   = ([double]$b.render_ns - [double]$a.render_ns) / 1e9 / $dt
        render_jobs   = ([double]$b.render_jobs - [double]$a.render_jobs) / $dt
        bin_busy      = ([double]$b.bin_ns - [double]$a.bin_ns) / 1e9 / $dt
        # Kernel ticks are 1/100 s: ticks per second over 100 is the share of one core.
        homeview_core = $ticks / 100.0 / $dt
        cage_core     = $cage / 100.0 / $dt
        cpu_mhz       = (([double]$b.cpu0_khz + [double]$b.cpu1_khz + [double]$b.cpu2_khz + [double]$b.cpu3_khz) / 4000.0)
        temp_c        = [double]$b.temp_c
        throttled     = $b.throttled
    }
}

function Stat($values) {
    $sorted = @($values | Sort-Object)
    if ($sorted.Count -eq 0) { return $null }
    return [pscustomobject]@{
        mean   = ($sorted | Measure-Object -Average).Average
        median = $sorted[[int][math]::Floor($sorted.Count / 2)]
        max    = $sorted[-1]
    }
}

$busy = Stat ($intervals | ForEach-Object { $_.render_busy })
$jobs = Stat ($intervals | ForEach-Object { $_.render_jobs })
$bin = Stat ($intervals | ForEach-Object { $_.bin_busy })
$core = Stat ($intervals | ForEach-Object { $_.homeview_core })
$cage = Stat ($intervals | ForEach-Object { $_.cage_core })
$mhz = Stat ($intervals | ForEach-Object { $_.cpu_mhz })
$temp = Stat ($intervals | ForEach-Object { $_.temp_c })
$throttledSeen = @($intervals | ForEach-Object { $_.throttled } | Sort-Object -Unique)
$uvBefore = [int]$before['undervoltage_lines']
$uvAfter = [int]$after['undervoltage_lines']
$disturbed = ($uvAfter -gt $uvBefore) -or (@($throttledSeen | Where-Object { ([Convert]::ToInt32($_, 16) -band 0x7) -ne 0 }).Count -gt 0)

$fmt = [Globalization.CultureInfo]::InvariantCulture
function P($x) { if ($null -eq $x) { '-' } else { ($x * 100).ToString('0.0', $fmt) + '%' } }
function N($x, $f = '0.0') { if ($null -eq $x) { '-' } else { $x.ToString($f, $fmt) } }

$lines = @(
    "run $(Split-Path $Run -Leaf): rc $($result['rc']), $($result['run_s']) s, backend $($result['backend']), frame_read $($result['frame_read'])",
    "power: undervoltage lines $uvBefore -> $uvAfter, throttled before $($before['throttled']) after $($after['throttled']), seen during: $($throttledSeen -join ' ')  => $(if ($disturbed) { 'POWER-DISTURBED' } else { 'clean' })",
    "v3d render busy: mean $(P $busy.mean), median $(P $busy.median), max $(P $busy.max); render jobs/s mean $(N $jobs.mean '0') median $(N $jobs.median '0'); bin busy mean $(P $bin.mean)",
    "cpu: homeview mean $(P $core.mean) of one core (max $(P $core.max)), cage mean $(P $cage.mean); cpu clock mean $(N $mhz.mean '0') MHz (min-max governor $($before['cpu_min_max_khz'])); temp mean $(N $temp.mean) C max $(N $temp.max) C",
    "seconds sampled while running: $($intervals.Count)"
)
$lines | ForEach-Object { Write-Output $_ }

if ($Json) {
    $out = [pscustomobject]@{
        run = (Split-Path $Run -Leaf); rc = $result['rc']; run_s = $result['run_s']
        power_disturbed = $disturbed; undervoltage_before = $uvBefore; undervoltage_after = $uvAfter
        throttled_before = $before['throttled']; throttled_after = $after['throttled']; throttled_seen = $throttledSeen
        render_busy = $busy; render_jobs_per_s = $jobs; bin_busy = $bin
        homeview_core = $core; cage_core = $cage; cpu_mhz = $mhz; temp_c = $temp
        intervals = $intervals
    }
    $path = Join-Path $Run 'pi-summary.json'
    [IO.File]::WriteAllText($path, ($out | ConvertTo-Json -Depth 5), (New-Object Text.UTF8Encoding($false)))
    Write-Output "wrote $path"
}
