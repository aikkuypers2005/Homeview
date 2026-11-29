<#
.SYNOPSIS
    The one tool for working on the owner's Raspberry Pi (ssh host `homeview-pi`).

.DESCRIPTION
    Commands:
      status                      Power, temperature, CPU, Homeview service, program, lock, GPU load.
      lock    -Holder <name>      Take the Pi for <name> (refused while someone else holds it).
      unlock  -Holder <name>      Give the Pi back. -Force drops someone else's (stale or not).
      bench   -Holder <name> -ProgramArgs <args...>
                                  Stop homeview.service, run Homeview under cage as user homeview
                                  in a scratch folder under /tmp, sample power and GPU before,
                                  during and after, bring the files back, start the service again.
      restore                     Stop any bench run and make sure homeview.service runs the
                                  installed program. Safe to run at any time.
      sh      -Holder <name> -Command <text>
                                  Run one shell command on the Pi as root (holder must have the lock).
      fetch   -Branch <perf/x>    Download the newest Pi build of that branch from GitHub Actions.

    Program for bench: -Program installed (default), a local file path (sent to /tmp on the Pi),
    or -Branch perf/x (the newest Pi build of that branch from GitHub Actions).

    Everything this tool leaves on the Pi lives under /tmp and /run or in transient systemd units,
    so a restart of the Pi removes all of it.

.EXAMPLE
    powershell -File scripts\pi.ps1 status
    powershell -File scripts\pi.ps1 lock -Holder measure -Minutes 60
    powershell -File scripts\pi.ps1 bench -Holder measure -ArgLine '--bench bench.txt'
    powershell -File scripts\pi.ps1 bench -Holder measure -Branch perf/measure -ArgLine '--bench bench.txt'
    powershell -File scripts\pi.ps1 unlock -Holder measure
#>
[CmdletBinding()]
param(
    [Parameter(Position = 0, Mandatory = $true)]
    [ValidateSet('status', 'lock', 'unlock', 'bench', 'restore', 'sh', 'fetch')]
    [string]$Action,

    # Who is using the Pi: your swarm name. Defaults to $env:PI_HOLDER.
    [string]$Holder = $env:PI_HOLDER,

    # How long a lock lasts before it counts as abandoned.
    [int]$Minutes = 30,

    # 'installed', or the path of a Linux aarch64 homeview binary on this PC.
    [string]$Program = 'installed',

    # Take the program from the newest successful Pi build of this branch.
    [string]$Branch = '',

    # Arguments for Homeview after `--fullscreen` (the launcher always passes that one).
    [string[]]$ProgramArgs = @(),

    # The same as one string split at spaces, e.g. -ArgLine '--bench bench.txt'. Use this with
    # `powershell -File`, which hands '-ProgramArgs a,b' over as the single word "a,b".
    [string]$ArgLine = '',

    # Options for cage itself. The launcher uses -s; add -D for cage's and wlroots' debug log.
    [string]$CageArgs = '-s',

    # Extra environment for the run, as NAME=value. Later entries win over the service's own.
    [string[]]$SetEnv = @(),

    # Seconds the program may run before it is stopped.
    [int]$TimeLimit = 240,

    # Where bench results go on this PC. Default: target\pi\<run id> in this working copy.
    [string]$Out = '',

    # For `sh`: the command to run.
    [string]$Command = '',

    [switch]$Force
)

Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'

$PiHost = 'homeview-pi'
$SshOpts = @('-o', 'BatchMode=yes', '-o', 'ConnectTimeout=15', '-o', 'ServerAliveInterval=10', '-o', 'ServerAliveCountMax=3')
$RepoRoot = Split-Path -Parent $PSScriptRoot
$Utf8NoBom = New-Object System.Text.UTF8Encoding $false

function Quote-Sh([string]$s) {
    return "'" + $s.Replace("'", "'\''") + "'"
}

function Assert-Holder {
    if (-not $script:Holder) { throw 'Say who you are: -Holder <your swarm name> (or set $env:PI_HOLDER).' }
    if ($script:Holder -notmatch '^[a-z0-9][a-z0-9_-]{0,31}$') { throw "Holder '$script:Holder' must be lowercase letters, digits, - or _." }
}

# Shell helpers shared by every script sent to the Pi. Uptime (not the wall clock) dates the
# lock, because the Pi's clock jumps when it finds the network, and /run is cleared on restart
# together with the lock, so uptime is always the right clock for it.
$PiCommon = @'
set -u
LOCK=/run/hv-pi.lock
BASE=/tmp/hv-bench
up() { read -r u _ < /proc/uptime; echo "${u%%.*}"; }
# Prints "<holder> <seconds left>" for a live lock, nothing for no lock or a stale one.
lock_info() {
    [ -r "$LOCK" ] || return 0
    read -r h t m < "$LOCK" || return 0
    now=$(up)
    left=$((t + m * 60 - now))
    [ "$left" -gt 0 ] || return 0
    echo "$h $left"
}
# take_lock <holder> <minutes>: refuses while someone else holds a live lock.
take_lock() {
    exec 9>/run/hv-pi.lock.guard
    flock -w 10 9 || { echo "error=could not get the lock guard"; exit 3; }
    cur=$(lock_info)
    if [ -n "$cur" ] && [ "${cur%% *}" != "$1" ]; then
        echo "error=the Pi is locked by ${cur%% *} for another ${cur##* } s"
        exit 4
    fi
    if [ -n "$cur" ]; then echo "lock_was=held"; else echo "lock_was=free"; fi
    echo "$1 $(up) $2" > "$LOCK"
    flock -u 9
}
need_lock() {
    cur=$(lock_info)
    if [ -z "$cur" ] || [ "${cur%% *}" != "$1" ]; then
        echo "error=$1 does not hold the lock (lock: ${cur:-none}); run: pi.ps1 lock -Holder $1"
        exit 4
    fi
}
'@

# Status as key=value lines; also written into every bench run (before, after, restored).
$PiStatus = @'
hv_status() {
    echo "uptime_s=$(up)"
    echo "throttled=$(vcgencmd get_throttled | cut -d= -f2)"
    echo "temp=$(vcgencmd measure_temp | cut -d= -f2)"
    echo "undervoltage_lines=$(dmesg | grep -c 'Undervoltage detected')"
    for c in 0 1 2 3; do
        echo "cpu${c}_khz=$(cat /sys/devices/system/cpu/cpu$c/cpufreq/scaling_cur_freq)"
    done
    echo "governor=$(cat /sys/devices/system/cpu/cpu0/cpufreq/scaling_governor)"
    echo "cpu_min_max_khz=$(cat /sys/devices/system/cpu/cpu0/cpufreq/scaling_min_freq)-$(cat /sys/devices/system/cpu/cpu0/cpufreq/scaling_max_freq)"
    echo "arm_clock_hz=$(vcgencmd measure_clock arm | cut -d= -f2)"
    echo "v3d_clock_hz=$(vcgencmd measure_clock v3d | cut -d= -f2)"
    echo "service=$(systemctl is-active homeview.service)"
    mp=$(systemctl show -p MainPID --value homeview.service)
    echo "service_main_pid=$mp"
    [ "$mp" != 0 ] && echo "service_age_s=$(ps -o etimes= -p "$mp" | tr -d ' ')"
    hp=$(pgrep -n '^homeview')
    if [ -n "$hp" ]; then
        echo "program=$(readlink /proc/$hp/exe)"
        echo "program_cmdline=$(tr '\0' ' ' < /proc/$hp/cmdline)"
        echo "program_cwd=$(readlink /proc/$hp/cwd)"
        echo "program_sha256=$(sha256sum "/proc/$hp/exe" | cut -c1-16)"
    else
        echo "program=none"
    fi
    echo "installed_sha256=$(sha256sum /usr/local/bin/homeview | cut -c1-16)"
    [ -r /run/homeos-graphics/choice ] && echo "graphics_choice=$(tr '\n' ' ' < /run/homeos-graphics/choice)"
    l=$(lock_info); echo "lock=${l:-none}"
    echo "bench_units=$(systemctl list-units --all --plain --no-legend 'hv-bench-*' | awk '{print $1}' | tr '\n' ' ')"
    g=/sys/devices/platform/v3dbus/fec00000.v3d/gpu_stats
    a=$(awk '$1=="render"||$1=="bin"{print $1, $2, $3, $4}' "$g" | tr '\n' ' ')
    sleep 1
    b=$(awk '$1=="render"||$1=="bin"{print $1, $2, $3, $4}' "$g" | tr '\n' ' ')
    echo "$a $b" | awk '{
        dt = $10 - $2;
        printf "gpu_bin_busy_pct=%.1f\ngpu_bin_jobs_per_s=%.1f\n", 100 * ($12 - $4) / dt, ($11 - $3) * 1e9 / dt;
        printf "gpu_render_busy_pct=%.1f\ngpu_render_jobs_per_s=%.1f\n", 100 * ($16 - $8) / dt, ($15 - $7) * 1e9 / dt }'
    echo "gpu_stats_raw=$b"
}
'@

# Written to /tmp/hv-bench/bin on every bench start. lib.sh: sampling and state.
$PiLib = $PiCommon + "`n" + $PiStatus + "`n" + @'
R="$BASE/runs/$ID"
st() { echo "$1" > "$R/state"; echo "$(up) $1" >> "$R/events.log"; }
GPU=/sys/devices/platform/v3dbus/fec00000.v3d/gpu_stats
sample_line() {
    t=$(cat /proc/uptime | cut -d' ' -f1)
    th=$(vcgencmd get_throttled | cut -d= -f2)
    tc=$(vcgencmd measure_temp | sed "s/temp=//; s/'C//")
    f=""
    for c in 0 1 2 3; do f="$f	$(cat /sys/devices/system/cpu/cpu$c/cpufreq/scaling_cur_freq)"; done
    uv=$(dmesg | grep -c 'Undervoltage detected')
    g=$(awk '$1=="bin"{b=$3"\t"$4} $1=="render"{r=$3"\t"$4; ts=$2} END{print ts"\t"b"\t"r}' "$GPU")
    hp=$(pgrep -n '^homeview'); hv=""; [ -n "$hp" ] && hv=$(cut -d' ' -f14,15 "/proc/$hp/stat" | tr ' ' '\t')
    cp=$(pgrep -xn cage); cg=""; [ -n "$cp" ] && cg=$(cut -d' ' -f14,15 "/proc/$cp/stat" | tr ' ' '\t')
    printf '%s\t%s\t%s%s\t%s\t%s\t%s\t%s\n' "$t" "$th" "$tc" "$f" "$uv" "$g" "${hv:-	}" "${cg:-	}"
}
sampler() {
    printf 'uptime_s\tthrottled\ttemp_c\tcpu0_khz\tcpu1_khz\tcpu2_khz\tcpu3_khz\tundervoltage_lines\tgpu_ts_ns\tbin_jobs\tbin_ns\trender_jobs\trender_ns\thomeview_utime_ticks\thomeview_stime_ticks\tcage_utime_ticks\tcage_stime_ticks\n' > "$R/samples.tsv"
    while :; do sample_line >> "$R/samples.tsv"; sleep 1; done
}
'@

# The bench run itself, in transient unit hv-bench-<id> (so it outlives the ssh session).
$PiSupervise = @'
#!/bin/sh
ID=$1
. /tmp/hv-bench/bin/lib.sh
. "$R/params.sh"

st waiting-for-service-age
# homeos-launch.sh counts an exit within 20 s of its start as a failed start and after two of
# them falls back to GL; stopping the service that early would trip it, so wait until the
# launcher has run for 25 s.
for i in $(seq 1 40); do
    [ "$(systemctl is-active homeview.service)" = active ] || break
    mp=$(systemctl show -p MainPID --value homeview.service)
    [ "$mp" != 0 ] || break
    age=$(ps -o etimes= -p "$mp" | tr -d ' ')
    [ "${age:-0}" -ge 25 ] && break
    sleep 1
done

hv_status > "$R/before.txt"
backend=vulkan; frame_read=on
if [ -r /run/homeos-graphics/choice ]; then
    b=$(sed -n 's/^WGPU_BACKEND=//p' /run/homeos-graphics/choice); [ -n "$b" ] && backend=$b
    f=$(sed -n 's/^frame_read=//p' /run/homeos-graphics/choice); [ -n "$f" ] && frame_read=$f
fi
nfr=""; [ "$frame_read" = off ] && nfr="HOMEVIEW_NO_FRAME_READ=1"

st stopping-service
systemctl stop homeview.service
for i in $(seq 1 40); do pgrep -x cage > /dev/null || break; sleep 0.5; done
if pgrep -x cage > /dev/null; then
    echo "rc=none" > "$R/result.txt"; echo "error=cage of the service did not stop" >> "$R/result.txt"
    st error; exit 1
fi

# Our own runtime folder: the service's RuntimeDirectory is removed when it stops.
install -d -m 0700 -o homeview -g homeview /run/hv-bench-run
sampler &
sp=$!
sleep 3
st running
t0=$(up)
cd "$R/work"
# Same user, groups (tty audio video input render, as SupplementaryGroups in the unit) and
# environment as homeview.service + homeos-launch.sh; HOME and the shader cache point into
# /tmp so that nothing under /var/lib/homeview is read or written.
timeout -k 10 "$LIMIT" setpriv --reuid="$(id -u homeview)" --regid="$(id -g homeview)" --init-groups \
    env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin HOME="$R/work" USER=homeview \
    LOGNAME=homeview LANG=C.UTF-8 XDG_RUNTIME_DIR=/run/hv-bench-run XDG_CACHE_HOME="$BASE/cache" \
    WLR_LIBINPUT_NO_DEVICES=1 RUST_LOG=info,homeview=debug WGPU_BACKEND="$backend" $nfr \
    "$@" > "$R/program.log" 2>&1 < /dev/null
rc=$?
t1=$(up)
st program-ended
sleep 3
kill "$sp" 2> /dev/null
hv_status > "$R/after.txt"
uv0=$(sed -n 's/^undervoltage_lines=//p' "$R/before.txt")
uv1=$(sed -n 's/^undervoltage_lines=//p' "$R/after.txt")
pd=no; [ "$uv1" != "$uv0" ] && pd=yes
th=$(sed -n 's/^throttled=//p' "$R/after.txt")
to=no; [ "$rc" = 124 ] || [ "$rc" = 137 ] && to=yes
{
    echo "rc=$rc"
    echo "timed_out=$to"
    echo "run_s=$((t1 - t0))"
    echo "backend=$backend"
    echo "frame_read=$frame_read"
    echo "undervoltage_lines_before=$uv0"
    echo "undervoltage_lines_after=$uv1"
    echo "power_disturbed=$pd"
    echo "throttled_after=$th"
} > "$R/result.txt"
sz=$(stat -c %s "$R/program.log")
[ "$sz" -gt 4000000 ] && gzip "$R/program.log"
st finished
exit 0
'@

# ExecStopPost of hv-bench-<id>: runs however the bench ended (done, failed, timed out, stopped).
$PiRestore = @'
#!/bin/sh
ID=$1
. /tmp/hv-bench/bin/lib.sh
[ -e "$R/result.txt" ] || echo "rc=killed" > "$R/result.txt"
st restoring
rm -rf /run/hv-bench-run
systemctl start --no-block homeview.service
ok=no
for i in $(seq 1 60); do
    sleep 0.5
    [ "$(systemctl is-active homeview.service)" = active ] || continue
    hp=$(pgrep -xn homeview) || continue
    [ "$(readlink /proc/$hp/exe)" = /usr/local/bin/homeview ] && { ok=yes; break; }
done
sleep 2
hv_status > "$R/restored.txt"
echo "service_restored=$ok" >> "$R/result.txt"
if [ "$ok" = yes ]; then st done; else st done-restore-failed; fi
'@

function Invoke-PiScript([string]$Body, [hashtable]$Vars = @{}) {
    $lines = New-Object System.Collections.Generic.List[string]
    $lines.Add('#!/bin/sh')
    foreach ($k in $Vars.Keys) { $lines.Add("$k=$(Quote-Sh ([string]$Vars[$k]))") }
    $text = ($lines -join "`n") + "`n" + $PiCommon + "`n" + $PiStatus + "`n" + $Body + "`n"
    $text = $text.Replace("`r`n", "`n")
    $tmp = [System.IO.Path]::GetTempFileName()
    $out = "$tmp.out"; $err = "$tmp.err"
    try {
        [System.IO.File]::WriteAllText($tmp, $text, $Utf8NoBom)
        $p = Start-Process -FilePath 'ssh' -ArgumentList ($SshOpts + @($PiHost, 'sh', '-s')) -NoNewWindow -PassThru `
            -RedirectStandardInput $tmp -RedirectStandardOutput $out -RedirectStandardError $err
        $null = $p.Handle  # PS 5.1 reports no ExitCode unless the handle is taken right away
        if (-not $p.WaitForExit(180 * 1000)) {
            try { $p.Kill() } catch {}
            return [pscustomobject]@{ Code = 255; Lines = @('error=ssh gave no answer within 180 s') }
        }
        $p.WaitForExit()
        $o = @(Get-Content -LiteralPath $out) + @(Get-Content -LiteralPath $err)
        return [pscustomobject]@{ Code = $p.ExitCode; Lines = $o }
    }
    finally {
        Remove-Item -LiteralPath $tmp, $out, $err -ErrorAction SilentlyContinue
    }
}

function Invoke-PiLine([string]$Cmd, [int]$TimeoutSec = 60) {
    # A hard limit of our own: over Wi-Fi an ssh can stall during its handshake, where neither
    # ConnectTimeout nor ServerAliveInterval applies (seen: a status poll hung for minutes).
    $tmp = [System.IO.Path]::GetTempFileName()
    $out = "$tmp.out"; $err = "$tmp.err"
    try {
        $argList = $SshOpts + @($PiHost, "`"$Cmd`"")
        $p = Start-Process -FilePath 'ssh' -ArgumentList $argList -NoNewWindow -PassThru `
            -RedirectStandardInput $tmp -RedirectStandardOutput $out -RedirectStandardError $err
        $null = $p.Handle  # PS 5.1 reports no ExitCode unless the handle is taken right away
        if (-not $p.WaitForExit($TimeoutSec * 1000)) {
            try { $p.Kill() } catch {}
            return [pscustomobject]@{ Code = 255; Lines = @("error=ssh gave no answer within $TimeoutSec s") }
        }
        $p.WaitForExit()
        $o = @(Get-Content -LiteralPath $out) + @(Get-Content -LiteralPath $err)
        return [pscustomobject]@{ Code = $p.ExitCode; Lines = @($o | ForEach-Object { "$_" }) }
    }
    finally {
        Remove-Item -LiteralPath $tmp, $out, $err -ErrorAction SilentlyContinue
    }
}

function Get-Kv($lines) {
    $h = @{}
    foreach ($l in $lines) { if ("$l" -match '^([a-z0-9_]+)=(.*)$') { $h[$Matches[1]] = $Matches[2] } }
    return $h
}

function Get-BranchBuild([string]$Name) {
    # Newest successful run of the Pi build workflow for this branch.
    $runs = (& gh run list --workflow pi-build.yml --branch $Name --status success --limit 1 --json databaseId,headSha,createdAt) | ConvertFrom-Json
    if (-not $runs -or @($runs).Count -eq 0) { throw "No successful Pi build for branch $Name (workflow pi-build.yml)." }
    $run = @($runs)[0]
    $dir = Join-Path $RepoRoot ("target\pi\builds\" + $run.headSha.Substring(0, 12))
    $bin = Join-Path $dir 'homeview'
    if (-not (Test-Path -LiteralPath $bin)) {
        New-Item -ItemType Directory -Force -Path $dir | Out-Null
        & gh run download $run.databaseId --name homeview-aarch64 --dir $dir
        if ($LASTEXITCODE -ne 0) { throw "gh run download failed for run $($run.databaseId)." }
    }
    Write-Host "Build of $Name at $($run.headSha.Substring(0, 12)) (run $($run.databaseId), $($run.createdAt)): $bin"
    return $bin
}

function Send-Program([string]$Path) {
    $sha = (Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash.ToLower()
    $remote = "/tmp/hv-bench/bin/homeview-$($sha.Substring(0, 16))"
    $chk = Invoke-PiLine "test -x $remote && sha256sum $remote | cut -c1-64"
    if ($chk.Code -ne 0 -or ($chk.Lines -join '') -ne $sha) {
        $mk = Invoke-PiLine 'install -d -m 0755 /tmp/hv-bench /tmp/hv-bench/bin'
        if ($mk.Code -ne 0) { throw "Could not make /tmp/hv-bench/bin: $($mk.Lines -join ' ')" }
        & scp -q @SshOpts $Path "${PiHost}:$remote.part"
        if ($LASTEXITCODE -ne 0) { throw 'scp of the program failed.' }
        $fin = Invoke-PiLine "chmod 0755 $remote.part && mv $remote.part $remote && sha256sum $remote | cut -c1-64"
        if (($fin.Lines -join '') -ne $sha) { throw "Program arrived damaged: $($fin.Lines -join ' ')" }
    }
    return $remote
}

switch ($Action) {
    'status' {
        $r = Invoke-PiScript 'hv_status'
        $r.Lines | ForEach-Object { Write-Output $_ }
        exit $r.Code
    }
    'lock' {
        Assert-Holder
        $r = Invoke-PiScript 'take_lock "$HOLDER" "$MINUTES"; echo "lock=$(lock_info)"' @{ HOLDER = $Holder; MINUTES = $Minutes }
        $r.Lines | ForEach-Object { Write-Output $_ }
        exit $r.Code
    }
    'unlock' {
        Assert-Holder
        $body = @'
cur=$(lock_info)
if [ -z "$cur" ]; then rm -f "$LOCK"; echo "lock=none"; exit 0; fi
if [ "${cur%% *}" != "$HOLDER" ] && [ "$FORCE" != 1 ]; then echo "error=the lock belongs to ${cur%% *}; not yours to drop"; exit 4; fi
rm -f "$LOCK"; echo "lock=none (was: $cur)"
'@
        $r = Invoke-PiScript $body @{ HOLDER = $Holder; FORCE = $(if ($Force) { '1' } else { '0' }) }
        $r.Lines | ForEach-Object { Write-Output $_ }
        exit $r.Code
    }
    'restore' {
        $body = @'
for u in $(systemctl list-units --all --plain --no-legend 'hv-bench-*' | awk '{print $1}'); do
    echo "stopping=$u"; systemctl stop "$u"
done
systemctl is-active homeview.service > /dev/null || systemctl start homeview.service
sleep 2
hv_status | grep -E '^(service|program|program_sha256|installed_sha256|bench_units)='
'@
        $r = Invoke-PiScript $body
        $r.Lines | ForEach-Object { Write-Output $_ }
        exit $r.Code
    }
    'sh' {
        Assert-Holder
        if (-not $Command) { throw 'Give -Command "<shell command>".' }
        $r = Invoke-PiScript ('need_lock "$HOLDER"' + "`n" + $Command) @{ HOLDER = $Holder }
        $r.Lines | ForEach-Object { Write-Output $_ }
        exit $r.Code
    }
    'fetch' {
        if (-not $Branch) { throw 'Give -Branch <name>.' }
        Get-BranchBuild $Branch | Out-Null
        exit 0
    }
    'bench' {
        Assert-Holder
        if ($TimeLimit -lt 10 -or $TimeLimit -gt 1800) { throw '-TimeLimit must be 10..1800 seconds.' }
        foreach ($e in $SetEnv) { if ($e -notmatch '^[A-Za-z_][A-Za-z0-9_]*=') { throw "-SetEnv entry '$e' is not NAME=value." } }

        $piProgram = '/usr/local/bin/homeview'
        if ($Branch) { $piProgram = Send-Program (Get-BranchBuild $Branch) }
        elseif ($Program -ne 'installed') {
            if (-not (Test-Path -LiteralPath $Program)) { throw "No such file: $Program" }
            $piProgram = Send-Program (Resolve-Path -LiteralPath $Program).Path
        }

        if ($ArgLine) { $ProgramArgs = @($ProgramArgs) + @($ArgLine.Split(@(' ', "`t"), [StringSplitOptions]::RemoveEmptyEntries)) }
        foreach ($a in $ProgramArgs) {
            if ($a -match '^--[a-z-]+,') { throw "Argument '$a' looks like a list squashed by powershell -File; use -ArgLine '$($a.Replace(',', ' '))'." }
        }
        $id = (Get-Date).ToString('yyyyMMdd-HHmmss') + "-$Holder"
        $cageOpts = @($CageArgs.Split(@(' '), [StringSplitOptions]::RemoveEmptyEntries))
        foreach ($c in $cageOpts) { if ($c -notmatch '^-[A-Za-z]+$') { throw "-CageArgs takes plain options like '-s -D', not '$c'." } }
        $cmd = @($SetEnv) + @('/usr/bin/cage') + $cageOpts + @('--', $piProgram, '--fullscreen') + @($ProgramArgs)
        $params = "LIMIT=$TimeLimit`nset --"
        foreach ($c in $cmd) { $params += ' ' + (Quote-Sh $c) }

        $lockMinutes = [Math]::Max($Minutes, [int][Math]::Ceiling(($TimeLimit + 300) / 60))
        $startBody = @'
take_lock "$HOLDER" "$MINUTES"
if [ -n "$(systemctl list-units --all --plain --no-legend 'hv-bench-*')" ]; then
    echo "error=another bench run is still present: $(systemctl list-units --all --plain --no-legend 'hv-bench-*' | awk '{print $1}')"
    exit 5
fi
[ -x "$PROG" ] || { echo "error=no program at $PROG"; exit 6; }
install -d -m 0755 "$BASE" "$BASE/bin" "$BASE/runs" "$BASE/runs/$ID"
install -d -m 0755 -o homeview -g homeview "$BASE/runs/$ID/work" "$BASE/cache"
printf '%s\n' "$PARAMS" > "$BASE/runs/$ID/params.sh"
printf '%s\n' "$LIB" > "$BASE/bin/lib.sh"
printf '%s\n' "$SUPERVISE" > "$BASE/bin/supervise.sh"
printf '%s\n' "$RESTORE" > "$BASE/bin/restore.sh"
echo "queued" > "$BASE/runs/$ID/state"
systemd-run --unit="hv-bench-$ID" --collect --quiet \
    -p RuntimeMaxSec=$((LIMIT + 150)) -p TimeoutStopSec=90 \
    -p ExecStopPost="/bin/sh $BASE/bin/restore.sh $ID" \
    /bin/sh "$BASE/bin/supervise.sh" "$ID" || { echo "error=systemd-run failed"; exit 7; }
echo "started=hv-bench-$ID"
'@
        $vars = @{
            HOLDER = $Holder; MINUTES = $lockMinutes; ID = $id; PROG = $piProgram; LIMIT = $TimeLimit
            PARAMS = $params; LIB = $PiLib.Replace("`r`n", "`n"); SUPERVISE = $PiSupervise.Replace("`r`n", "`n"); RESTORE = $PiRestore.Replace("`r`n", "`n")
        }
        $r = Invoke-PiScript $startBody $vars
        $kv = Get-Kv $r.Lines
        if ($r.Code -ne 0 -or -not $kv.ContainsKey('started')) { $r.Lines | ForEach-Object { Write-Output $_ }; throw "Bench did not start (exit $($r.Code))." }
        Write-Host "Run $id started on the Pi: $piProgram --fullscreen $($ProgramArgs -join ' ') (limit ${TimeLimit} s)"

        $finished = $false
        $state = ''
        try {
            $deadline = (Get-Date).AddSeconds($TimeLimit + 300)
            while ((Get-Date) -lt $deadline) {
                Start-Sleep -Seconds 3
                $s = Invoke-PiLine "cat /tmp/hv-bench/runs/$id/state" 20
                if ($s.Code -ne 0) { Write-Host '  (no answer from the Pi; trying again)'; continue }
                $now = ($s.Lines -join '').Trim()
                if ($now -ne $state) { Write-Host "  $(Get-Date -Format HH:mm:ss) $now"; $state = $now }
                if ($state -like 'done*') { $finished = $true; break }
            }
        }
        finally {
            if (-not $finished) {
                # Interrupted or no end in sight: stopping the unit runs its ExecStopPost, which
                # starts homeview.service again.
                Write-Host "Stopping run $id on the Pi and putting the service back..."
                $null = Invoke-PiLine "systemctl stop hv-bench-$id; cat /tmp/hv-bench/runs/$id/state" 150
            }
        }

        $dest = $Out
        if (-not $dest) { $dest = Join-Path $RepoRoot "target\pi\$id" }
        New-Item -ItemType Directory -Force -Path $dest | Out-Null
        & scp -q -r @SshOpts "${PiHost}:/tmp/hv-bench/runs/$id/*" "$dest"
        if ($LASTEXITCODE -ne 0) { Write-Warning "Copying results failed; they are still on the Pi in /tmp/hv-bench/runs/$id" }
        # The working folder may hold files only homeview could write; they came along in work\.
        if ($kv['lock_was'] -eq 'free') { $null = Invoke-PiScript 'cur=$(lock_info); [ "${cur%% *}" = "$HOLDER" ] && rm -f "$LOCK"; true' @{ HOLDER = $Holder } }

        Write-Host "Results: $dest"
        $res = Join-Path $dest 'result.txt'
        if (Test-Path -LiteralPath $res) { Get-Content -LiteralPath $res | ForEach-Object { Write-Output $_ } }
        $rk = if (Test-Path -LiteralPath $res) { Get-Kv (Get-Content -LiteralPath $res) } else { @{} }
        $rs = Join-Path $dest 'restored.txt'
        if (Test-Path -LiteralPath $rs) {
            Get-Content -LiteralPath $rs | Where-Object { $_ -match '^(service|program|program_sha256|installed_sha256)=' } | ForEach-Object { Write-Output "restored: $_" }
        }
        if ($rk['service_restored'] -ne 'yes') { Write-Warning 'homeview.service is NOT confirmed back on the installed program. Run: pi.ps1 restore'; exit 2 }
        if ($rk['rc'] -ne '0') { exit 1 }
        exit 0
    }
}
