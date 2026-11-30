<#
.SYNOPSIS
    Proves that a change looks exactly like the reference and that every check still passes.

.DESCRIPTION
    Runs, in order: cargo fmt --check, cargo check (any warning fails), cargo test, then the
    three picture sets (92 screens in English, 92 in Dutch, 29 filmstrips) and compares every
    picture with the reference, point by point, with zero tolerance outside the agreed masks.
    Writes one line per differing picture, a side-by-side picture of each difference and a
    summary to the output folder. Exits non-zero on any failure.

    Runs in Windows PowerShell 5.1. Never touches the owner's settings: the pictures are made
    in the source folder, which must not hold config/preferences.json, homeview.toml or
    accounts.json (the sample home is used, which saves nothing).

.PARAMETER Source
    A working copy folder (checked as it is, uncommitted changes included) or a git branch or
    commit of this repository (checked out fresh, detached, under target\look-check\wt).

.PARAMETER Reference
    Folder holding en\, nl\, film\ and masks.txt. With -MakeReference the sets are written there.

.PARAMETER Out
    Where logs, pictures and the summary go. Default target\look-check\<label>-<time>.

.PARAMETER CompareOnly
    Skip cargo and the picture runs; compare the sets already in -Out with the reference.

.EXAMPLE
    powershell -NoProfile -File scripts\look-check.ps1 -Source perf/pager -Reference target\look-ref
#>
param(
    [string]$Source = '.',
    [string]$Reference = 'target\look-ref',
    [string]$Out = '',
    [string[]]$Sets = @('en', 'nl', 'film'),
    [switch]$MakeReference,
    [switch]$SkipCargoChecks,
    [switch]$CompareOnly,
    [switch]$PiMode,
    [switch]$RoundingMode,
    # Graphics level for the picture runs (full, balanced, reduced); empty = the program's
    # default (Automatic, which is Full on this PC). Balanced is what the Pi uses.
    [string]$Graphics = '',
    [int]$RunTimeoutSeconds = 300
)

$ErrorActionPreference = 'Stop'
# PowerShell -File turns "a,b" into one string, so accept comma-separated names too.
$Sets = @($Sets | ForEach-Object { $_ -split ',' } | Where-Object { $_ -ne '' })
# Both -PiMode and -RoundingMode accept per-channel rounding of 1 and isolated step-2 points
# (<= 0.01% in Pi mode, <= 0.05% in RoundingMode), failing on any step >= 3. PiMode implies
# -CompareOnly; RoundingMode runs the full check and saves side-by-side diffs for review.
$tolerance = 0
$maxStep2Bps = 0   # basis points (1 bp = 0.01%)
$saveToleratedDiff = $false
if ($PiMode) {
    $CompareOnly = $true
    $tolerance = 1
    $maxStep2Bps = 1
}
if ($RoundingMode) {
    $tolerance = 1
    $maxStep2Bps = 5
    $saveToleratedDiff = $true
}
$started = Get-Date
# The repository this script belongs to: worktrees and the shared build folder live in its target.
$home_repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$lookDir = Join-Path $home_repo 'target\look-check'
New-Item -ItemType Directory -Force -Path $lookDir | Out-Null

Add-Type -AssemblyName System.Drawing
if (-not ('LookDiff' -as [type])) {
    Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;

public class LookResult {
    public string Status;   // same, size, differ
    public long Count;      // differing points outside the masks (beyond the tolerance)
    public long Masked;     // differing points inside the masks (allowed)
    public long Small;      // points that differ by no more than the tolerance (Pi mode only)
    public long SmallFlat;  // of those, points inside a flat 5x5 patch of the reference
    public int SmallMax;    // largest difference among the tolerated points
    public long Step2;      // points that differ by 2 (accepted in Pi mode under 0.01%)
    public long TotalPixels;
    public int X0, Y0, X1, Y1, MaxDelta;
    public string Detail;
}

public static class LookDiff {
    static byte[] Read(Bitmap b, out int stride) {
        var r = new Rectangle(0, 0, b.Width, b.Height);
        var d = b.LockBits(r, ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
        stride = d.Stride;
        var bytes = new byte[d.Stride * b.Height];
        Marshal.Copy(d.Scan0, bytes, 0, bytes.Length);
        b.UnlockBits(d);
        return bytes;
    }

    // A point whose 5x5 neighbourhood in the reference is one single colour: inside a plain
    // fill, away from every edge, shadow and gradient.
    static bool Flat(byte[] p, int stride, int w, int h, int x, int y) {
        if (x < 2 || y < 2 || x >= w - 2 || y >= h - 2) return false;
        int c = y * stride + x * 4;
        for (int dy = -2; dy <= 2; dy++) for (int dx = -2; dx <= 2; dx++) {
            int o = (y + dy) * stride + (x + dx) * 4;
            if (p[o] != p[c] || p[o + 1] != p[c + 1] || p[o + 2] != p[c + 2] || p[o + 3] != p[c + 3]) return false;
        }
        return true;
    }

    // masks: x, y, w, h repeated. Every channel, alpha too, must match exactly elsewhere,
    // unless a tolerance is given (Pi mode / RoundingMode): points within tolerance or isolated
    // step-2 points within maxStep2Bps (basis points, 1 bp = 0.01%) are accepted and listed.
    public static LookResult Compare(string refPath, string newPath, int[] masks, string sidePath, int tolerance, int maxStep2Bps, bool saveToleratedDiff) {
        var res = new LookResult();
        using (var a = new Bitmap(refPath)) using (var b = new Bitmap(newPath)) {
            if (a.Width != b.Width || a.Height != b.Height) {
                res.Status = "size";
                res.Detail = "size " + b.Width + "x" + b.Height + ", reference " + a.Width + "x" + a.Height;
                return res;
            }
            int w = a.Width, h = a.Height, sa, sb;
            var pa = Read(a, out sa); var pb = Read(b, out sb);
            var inMask = new bool[w * h];
            for (int m = 0; m + 3 < masks.Length; m += 4)
                for (int y = Math.Max(0, masks[m + 1]); y < Math.Min(h, masks[m + 1] + masks[m + 3]); y++)
                    for (int x = Math.Max(0, masks[m]); x < Math.Min(w, masks[m] + masks[m + 2]); x++)
                        inMask[y * w + x] = true;
            var differ = new byte[w * h]; // 1 = tolerated small delta, 2 = > tolerance
            res.X0 = int.MaxValue; res.Y0 = int.MaxValue; res.X1 = -1; res.Y1 = -1;
            int tx0 = int.MaxValue, ty0 = int.MaxValue, tx1 = -1, ty1 = -1;
            for (int y = 0; y < h; y++) {
                for (int x = 0; x < w; x++) {
                    int i = y * sa + x * 4, j = y * sb + x * 4, d = 0;
                    for (int c = 0; c < 4; c++) d = Math.Max(d, Math.Abs(pa[i + c] - pb[j + c]));
                    if (d == 0) continue;
                    if (inMask[y * w + x]) { res.Masked++; continue; }
                    if (x < tx0) tx0 = x; if (y < ty0) ty0 = y;
                    if (x > tx1) tx1 = x; if (y > ty1) ty1 = y;
                    if (d <= tolerance) {
                        differ[y * w + x] = 1;
                        res.Small++;
                        if (d > res.SmallMax) res.SmallMax = d;
                        if (Flat(pa, sa, w, h, x, y)) res.SmallFlat++;
                        continue;
                    }
                    if (d == 2) res.Step2++;
                    differ[y * w + x] = 2;
                    res.Count++;
                    if (d > res.MaxDelta) res.MaxDelta = d;
                    if (x < res.X0) res.X0 = x; if (y < res.Y0) res.Y0 = y;
                    if (x > res.X1) res.X1 = x; if (y > res.Y1) res.Y1 = y;
                }
            }
            res.TotalPixels = (long)w * h;
            bool step2Accepted = tolerance > 0 && res.Count > 0 && res.MaxDelta <= 2 && res.Step2 * 10000L <= res.TotalPixels * maxStep2Bps;
            if (res.Count == 0 || step2Accepted) {
                res.Status = "same";
                if (saveToleratedDiff && (res.Small > 0 || res.Step2 > 0) && sidePath != null) {
                    res.X0 = tx0; res.Y0 = ty0; res.X1 = tx1; res.Y1 = ty1;
                    int maxS = res.Step2 > 0 ? 2 : res.SmallMax;
                    res.Detail = (res.Small + res.Step2) + " tolerated points, max step " + maxS + " of 255";
                    Side(a, b, pa, sa, differ, inMask, res, sidePath, true);
                }
                return res;
            }
            res.Status = "differ";
            res.Detail = res.Count + " points differ, within x " + res.X0 + ".." + res.X1 + " y " + res.Y0 + ".." + res.Y1 + ", largest step " + res.MaxDelta + " of 255";
            if (sidePath != null) Side(a, b, pa, sa, differ, inMask, res, sidePath, false);
            return res;
        }
    }

    // Reference | new | where they differ (magenta on a dimmed reference, cyan for tolerated
    // step 1, masks blue), and a magnified crop when the region is small enough.
    static void Side(Bitmap a, Bitmap b, byte[] pa, int sa, byte[] differ, bool[] inMask, LookResult r, string path, bool showTolerated) {
        int w = a.Width, h = a.Height;
        var map = new Bitmap(w, h, PixelFormat.Format32bppArgb);
        var md = map.LockBits(new Rectangle(0, 0, w, h), ImageLockMode.WriteOnly, PixelFormat.Format32bppArgb);
        var mb = new byte[md.Stride * h];
        for (int y = 0; y < h; y++) for (int x = 0; x < w; x++) {
            int i = y * sa + x * 4, o = y * md.Stride + x * 4, p = y * w + x;
            byte g = (byte)((pa[i] + pa[i + 1] + pa[i + 2]) / 9);
            if (differ[p] == 2) { mb[o] = 255; mb[o + 1] = 0; mb[o + 2] = 255; }
            else if (showTolerated && differ[p] == 1) { mb[o] = 255; mb[o + 1] = 255; mb[o + 2] = 0; }
            else if (inMask[p]) { mb[o] = (byte)Math.Min(255, g + 90); mb[o + 1] = g; mb[o + 2] = g; }
            else { mb[o] = g; mb[o + 1] = g; mb[o + 2] = g; }
            mb[o + 3] = 255;
        }
        Marshal.Copy(mb, 0, md.Scan0, mb.Length);
        map.UnlockBits(md);

        int bw = r.X1 - r.X0 + 1, bh = r.Y1 - r.Y0 + 1;
        bool zoom = bw <= 400 && bh <= 400;
        int zoomH = zoom ? 640 : 0, label = 28;
        using (var sheet = new Bitmap(w * 3, label + h + zoomH, PixelFormat.Format32bppArgb))
        using (var g = Graphics.FromImage(sheet))
        using (var font = new Font("Segoe UI", 13))
        using (var box = new Pen(Color.Yellow, 3)) {
            g.Clear(Color.FromArgb(30, 30, 30));
            g.DrawString("reference", font, Brushes.White, 8, 3);
            g.DrawString("new", font, Brushes.White, w + 8, 3);
            g.DrawString("differs (magenta), masked (blue): " + r.Detail, font, Brushes.White, 2 * w + 8, 3);
            g.DrawImageUnscaled(a, 0, label);
            g.DrawImageUnscaled(b, w, label);
            g.DrawImageUnscaled(map, 2 * w, label);
            for (int k = 0; k < 3; k++)
                g.DrawRectangle(box, k * w + r.X0 - 12, label + r.Y0 - 12, bw + 24, bh + 24);
            if (zoom) {
                int pad = 12;
                var crop = Rectangle.Intersect(new Rectangle(r.X0 - pad, r.Y0 - pad, bw + 2 * pad, bh + 2 * pad), new Rectangle(0, 0, w, h));
                float scale = Math.Min((zoomH - 8) / (float)crop.Height, (w - 16f) / crop.Width);
                var dest = new Size((int)(crop.Width * scale), (int)(crop.Height * scale));
                g.InterpolationMode = InterpolationMode.NearestNeighbor;
                g.PixelOffsetMode = PixelOffsetMode.Half;
                // Magnified: reference, new, and where they differ (a step of 1 is invisible by eye).
                g.DrawImage(a, new Rectangle(8, label + h + 4, dest.Width, dest.Height), crop, GraphicsUnit.Pixel);
                g.DrawImage(b, new Rectangle(w + 8, label + h + 4, dest.Width, dest.Height), crop, GraphicsUnit.Pixel);
                g.DrawImage(map, new Rectangle(2 * w + 8, label + h + 4, dest.Width, dest.Height), crop, GraphicsUnit.Pixel);
            }
            sheet.Save(path, ImageFormat.Png);
        }
        map.Dispose();
    }
}
"@
}

# --- helpers -----------------------------------------------------------------------------

$lines = New-Object System.Collections.Generic.List[string]
$failures = New-Object System.Collections.Generic.List[string]
function Say([string]$text) { $lines.Add($text); Write-Host $text }
function Fail([string]$text) { $failures.Add($text); Say "FAIL $text" }

# masks.txt: "<set>/<picture or wildcard> x y w h  # why". Lines starting with # are notes.
# "skip <set>/<picture or wildcard>  # why" leaves a picture out entirely (it does not repeat
# between two runs of the same code); every skipped picture is named in the summary.
function Read-Masks([string]$file) {
    $list = @()
    if (-not (Test-Path $file)) { return $list }
    foreach ($raw in Get-Content $file) {
        $line = ($raw -replace '#.*$', '').Trim()
        if ($line -eq '') { continue }
        $f = $line -split '\s+'
        if ($f.Count -eq 2 -and $f[0] -eq 'skip') {
            $list += [pscustomobject]@{ Pattern = $f[1]; Rect = $null }
            continue
        }
        if ($f.Count -ne 5) { throw "masks.txt: cannot read line '$raw'" }
        $list += [pscustomobject]@{ Pattern = $f[0]; Rect = @([int]$f[1], [int]$f[2], [int]$f[3], [int]$f[4]) }
    }
    return $list
}

function Is-Skipped([object[]]$masks, [string]$set, [string]$name) {
    foreach ($m in $masks) { if ($null -eq $m.Rect -and "$set/$name" -like $m.Pattern) { return $true } }
    return $false
}

function Masks-For([object[]]$masks, [string]$set, [string]$name) {
    $r = @()
    foreach ($m in $masks) { if ($null -ne $m.Rect -and "$set/$name" -like $m.Pattern) { $r += $m.Rect } }
    # The comma keeps an empty list a list: PowerShell would otherwise hand back nothing at all.
    return , ([int[]]$r)
}

# Runs Homeview from the source folder, with a time limit; returns its exit code.
function Run-Homeview([string]$exe, [string]$workDir, [string[]]$arguments, [string]$log) {
    # Windows PowerShell joins the arguments with spaces as they are; folders with spaces need quotes.
    $quoted = $arguments | ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } }
    $p = Start-Process -FilePath $exe -ArgumentList $quoted -WorkingDirectory $workDir -NoNewWindow -PassThru `
        -RedirectStandardOutput "$log.out" -RedirectStandardError $log
    # Without asking for the handle now, Windows PowerShell reports no exit code afterwards.
    $null = $p.Handle
    if (-not $p.WaitForExit($RunTimeoutSeconds * 1000)) {
        $p.Kill()
        return 'timeout'
    }
    return $p.ExitCode
}

function Cargo([string]$workDir, [string]$arguments, [string]$log) {
    Push-Location $workDir
    try { cmd /c "cargo $arguments > `"$log`" 2>&1" } finally { Pop-Location }
    return $LASTEXITCODE
}

# --- where the code comes from ----------------------------------------------------------

$described = ''
if (Test-Path $Source -PathType Container) {
    # A working copy, uncommitted changes included. It is still built from a fresh checkout:
    # cargo decides what to rebuild by file times, and with one shared build folder an edited
    # file older than the last build would be skipped silently (found by `stable`, #196).
    # `git stash create` records the uncommitted tracked changes as a commit without touching
    # the working copy.
    $folder = (Resolve-Path $Source).Path
    $label = Split-Path $folder -Leaf
    Push-Location $folder
    try {
        $commit = (cmd /c "git stash create 2>&1")
        if ($LASTEXITCODE -ne 0) { throw "git stash create failed in ${folder}: $commit" }
        if (-not $commit) { $commit = (git rev-parse HEAD) }
        $untracked = @(git status --porcelain --untracked-files=all | Where-Object { $_ -like '`?`? *' })
        $described = "working copy $folder at " + (git log --oneline -1) + ", uncommitted tracked files: " +
            (@(git status --porcelain --untracked-files=no).Count) + " (as $commit)"
    } finally { Pop-Location }
    if ($untracked.Count -gt 0) {
        Say "WARN $($untracked.Count) untracked files in $folder are NOT part of the check (git add them): $($untracked -join ', ')"
    }
} else {
    Push-Location $home_repo
    try {
        # Authors push their branches; fetch so their newest commits are here.
        cmd /c "git fetch -q origin 2>&1" | Out-Null
        $commit = (git rev-parse --verify --quiet "$Source^{commit}")
        if (-not $commit) { $commit = (git rev-parse --verify --quiet "origin/$Source^{commit}") }
        if (-not $commit) { throw "No folder, branch or commit called '$Source'." }
    } finally { Pop-Location }
    $label = ($Source -replace '[^A-Za-z0-9._-]', '_')
}

if ($CompareOnly) {
    $src = $home_repo
} else {
    # A fresh detached checkout: new file times, so cargo rebuilds what differs.
    $wt = Join-Path $lookDir 'wt'
    Push-Location $home_repo
    try {
        # Through cmd: Windows PowerShell turns git's progress lines on stderr into errors.
        if (Test-Path $wt) { cmd /c "git worktree remove --force `"$wt`" 2>&1" | Out-Null }
        if (Test-Path $wt) { Remove-Item -Recurse -Force $wt }
        cmd /c "git worktree prune 2>&1" | Out-Null
        cmd /c "git worktree add --detach `"$wt`" $commit 2>&1" | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "git worktree add failed for $commit" }
    } finally { Pop-Location }
    $src = $wt
    foreach ($private in 'config\preferences.json', 'config\homeview.toml', 'config\accounts.json') {
        if (Test-Path (Join-Path $src $private)) {
            throw "$src holds ${private}: refusing to run Homeview there."
        }
    }
}

if ($MakeReference) { $Out = $Reference }
if ($Out -eq '') { $Out = Join-Path $lookDir ("$label-" + (Get-Date -Format 'yyyyMMdd-HHmmss')) }
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$Out = (Resolve-Path $Out).Path
$diffDir = Join-Path $Out 'diff'

Push-Location $src
$head = (git log --oneline -1 2>$null)
Pop-Location
if ($described -eq '') { $described = $head }
Say "look-check of $described"
Say "reference: $Reference"
if ($Graphics -ne '') { Say "graphics level: $Graphics" }

# One build folder for every check, so a branch only rebuilds what it changed.
$env:CARGO_TARGET_DIR = Join-Path $lookDir 'cargo'
$exe = Join-Path $env:CARGO_TARGET_DIR 'debug\homeview.exe'

# --- cargo -------------------------------------------------------------------------------

if (-not $CompareOnly -and -not $SkipCargoChecks) {
    $t = Get-Date
    $code = Cargo $src 'fmt --all -- --check' "$Out\fmt.log"
    if ($code -ne 0) { Fail "cargo fmt --check: exit $code (see fmt.log)" } else { Say 'ok   cargo fmt --check' }

    $code = Cargo $src 'check --workspace --all-targets' "$Out\check.log"
    $warnings = (Select-String -Path "$Out\check.log" -Pattern '^warning' | Measure-Object).Count
    if ($code -ne 0 -or $warnings -gt 0) { Fail "cargo check: exit $code, warnings $warnings (see check.log)" }
    else { Say 'ok   cargo check --workspace --all-targets, no warnings' }

    # Every crate's tests, even after one fails, so the summary counts them all.
    function Test-Tally([string]$log) {
        $tally = @{ passed = 0; failed = 0; ignored = 0; names = @() }
        Select-String -Path $log -Pattern '^test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored' | ForEach-Object {
            $tally.passed += [int]$_.Matches[0].Groups[1].Value
            $tally.failed += [int]$_.Matches[0].Groups[2].Value
            $tally.ignored += [int]$_.Matches[0].Groups[3].Value
        }
        $tally.names = @(Select-String -Path $log -Pattern '^test (\S+) \.\.\. FAILED' | ForEach-Object { $_.Matches[0].Groups[1].Value })
        return $tally
    }
    $code = Cargo $src 'test --workspace --no-fail-fast' "$Out\test.log"
    $first = Test-Tally "$Out\test.log"
    if ($code -ne 0 -or $first.failed -gt 0) {
        # A few tests wait on real time and can miss on a busy machine: run the whole suite
        # once more. A test that then passes is reported as flaky, by name, not hidden.
        $code = Cargo $src 'test --workspace --no-fail-fast' "$Out\test-again.log"
        $again = Test-Tally "$Out\test-again.log"
        if ($code -ne 0 -or $again.failed -gt 0) {
            Fail "cargo test: exit $code, $($again.passed) passed, $($again.failed) failed, twice (see test.log, test-again.log)"
            foreach ($n in $again.names) { Say "     failed: $n" }
        } else {
            Say "ok   cargo test --workspace: $($again.passed) passed, $($again.ignored) ignored (second run)"
            foreach ($n in $first.names) { Say "WARN flaky: $n failed in the first run and passed in the second (test.log)" }
        }
    }
    else { Say "ok   cargo test --workspace: $($first.passed) passed, $($first.ignored) ignored" }
    Say ("     cargo took {0:N0} s" -f ((Get-Date) - $t).TotalSeconds)
}

# --- pictures ----------------------------------------------------------------------------

$runArgs = @{
    en   = @('--smoke-test-dir', '{0}')
    nl   = @('--language', 'nl', '--smoke-test-dir', '{0}')
    film = @('--filmstrip', '{0}')
}
if (-not $CompareOnly) {
    $t = Get-Date
    $code = Cargo $src 'build -q -p homeview-ui' "$Out\build.log"
    if ($code -ne 0) { Fail "cargo build -p homeview-ui: exit $code (see build.log)" }
    # Avoid Windows lock-screen DWM throttling of AutoVsync during PC picture captures.
    $hadPresentMode = Test-Path Env:ICED_PRESENT_MODE
    $prevPresentMode = $env:ICED_PRESENT_MODE
    $env:ICED_PRESENT_MODE = 'immediate'
    try {
        foreach ($set in $Sets) {
            if ($code -ne 0) { break }
            $dir = Join-Path $Out $set
            if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
            New-Item -ItemType Directory -Force -Path $dir | Out-Null
            $arguments = @($runArgs[$set] | ForEach-Object { $_ -f $dir })
            if ($Graphics -ne '') { $arguments += @('--graphics', $Graphics) }
            $ts = Get-Date
            $exit = Run-Homeview $exe $src $arguments "$Out\$set.log"
            $n = (Get-ChildItem $dir -Filter *.png).Count
            $bad = (Select-String -Path "$Out\$set.log" -Pattern ' (WARN|ERROR) ' | Measure-Object).Count
            $took = ((Get-Date) - $ts).TotalSeconds
            if ("$exit" -ne '0') { Fail ("pictures {0}: exit {1} after {2:N0} s, {3} pictures (see {0}.log)" -f $set, $exit, $took, $n) }
            else { Say ("ok   pictures {0}: {1} in {2:N0} s, {3} WARN/ERROR lines in {0}.log" -f $set, $n, $took, $bad) }
        }
    } finally {
        if ($hadPresentMode) { $env:ICED_PRESENT_MODE = $prevPresentMode } else { Remove-Item Env:ICED_PRESENT_MODE -ErrorAction SilentlyContinue }
    }
    Say ("     pictures took {0:N0} s" -f ((Get-Date) - $t).TotalSeconds)
}

# --- compare -----------------------------------------------------------------------------

if ($MakeReference) {
    Push-Location $src
    $commitFull = (git rev-parse HEAD 2>$null)
    Pop-Location
    @("made from $commitFull ($described)", "graphics level: $(if ($Graphics) { $Graphics } else { 'default' })", "made at $(Get-Date -Format s) on $env:COMPUTERNAME") |
        Set-Content -Encoding ASCII (Join-Path $Out 'made-from.txt')
} else {
    # .NET resolves relative paths against the process folder, not the PowerShell location.
    $Reference = (Resolve-Path $Reference).Path
    $masks = Read-Masks (Join-Path $Reference 'masks.txt')
    if (Test-Path $diffDir) { Remove-Item -Recurse -Force $diffDir }
    $differing = 0; $compared = 0; $maskedPics = 0; $tolerated = 0
    $skipped = New-Object System.Collections.Generic.List[string]
    foreach ($set in $Sets) {
        $refDir = Join-Path $Reference $set
        $newDir = Join-Path $Out $set
        if (-not (Test-Path $refDir)) { Fail "reference has no $set folder"; continue }
        $refNames = @(Get-ChildItem $refDir -Filter *.png | ForEach-Object Name)
        $newNames = @(if (Test-Path $newDir) { Get-ChildItem $newDir -Filter *.png | ForEach-Object Name })
        foreach ($name in $refNames) {
            if ($newNames -notcontains $name) { Fail "$set/$name is missing"; $differing++; continue }
            if (Is-Skipped $masks $set $name) { $skipped.Add("$set/$name"); continue }
            $compared++
            $side = Join-Path $diffDir ("$set-" + $name)
            New-Item -ItemType Directory -Force -Path $diffDir | Out-Null
            $r = [LookDiff]::Compare((Join-Path $refDir $name), (Join-Path $newDir $name), (Masks-For $masks $set $name), $side, $tolerance, $maxStep2Bps, $saveToleratedDiff)
            if ($r.Masked -gt 0) { $maskedPics++ }
            if ($r.Small -gt 0 -or ($tolerance -gt 0 -and $r.Step2 -gt 0 -and $r.Status -eq 'same')) {
                $tolerated++
                $tag = if ($PiMode) { 'pi  ' } else { 'rnd ' }
                $limitPct = $maxStep2Bps / 100.0
                $msg = "{0} {1}/{2}: {3} points differ by at most {4} ({5} of them inside plain fills)" -f $tag, $set, $name, $r.Small, $r.SmallMax, $r.SmallFlat
                if ($r.Step2 -gt 0 -and $r.Status -eq 'same') {
                    $pct = 100.0 * $r.Step2 / $r.TotalPixels
                    $msg += ("; {0} points at step 2 ({1:0.0000}%, within x {2}..{3} y {4}..{5}, accepted <= {6:0.00}%)" -f $r.Step2, $pct, $r.X0, $r.X1, $r.Y0, $r.Y1, $limitPct)
                }
                Say $msg
            }
            if ($r.Status -ne 'same') { $differing++; Fail "$set/${name}: $($r.Detail)" }
        }
        foreach ($name in $newNames) {
            if ($refNames -notcontains $name) { Fail "$set/$name is new (not in the reference)"; $differing++ }
        }
    }
    Say "compared $compared pictures: $differing differ; $maskedPics had differences only inside agreed masks"
    if ($PiMode) { Say "Pi mode: $tolerated pictures differ within accepted rounding (<= 1, or step 2 <= 0.01%)" }
    elseif ($RoundingMode) { Say "Rounding mode: $tolerated pictures differ within accepted rounding (<= 1, or step 2 <= 0.05%)" }
    if ($skipped.Count -gt 0) {
        Say ("NOT JUDGED ({0}, they do not repeat between runs of the same code): {1}" -f $skipped.Count, ($skipped -join ' '))
    }
    if ($differing -gt 0 -or ($saveToleratedDiff -and $tolerated -gt 0)) { Say "side-by-side pictures: $diffDir" }
}

$total = ((Get-Date) - $started).TotalSeconds
if ($failures.Count -eq 0) { Say ("PASS in {0:N0} s" -f $total) } else { Say ("FAILED ({0} problems) in {1:N0} s" -f $failures.Count, $total) }
$lines | Set-Content -Encoding ASCII (Join-Path $Out 'summary.txt')
if ($failures.Count -eq 0) { exit 0 } else { exit 1 }
