<#
.SYNOPSIS
    Publishes a Homeview update to GitHub.

.DESCRIPTION
    Sets the version number, commits, tags the commit and pushes. GitHub then builds
    Homeview for the Raspberry Pi, signs it and publishes the release; displays find it
    under Settings > General > Software Update a few minutes later.

    A plain version (0.2.0) is a Stable update: displays show a prompt and a badge.
    A version with a suffix (0.3.0-beta.1) is an Experimental update: it only appears on
    the Experimental tab and is never installed by itself.

.EXAMPLE
    .\scripts\release.ps1 0.2.0 -Notes "Wi-Fi can be set up on the display.", "Software Update."

.EXAMPLE
    .\scripts\release.ps1 0.3.0-beta.1 -Notes "Trying a new look for the Weather sky."

.EXAMPLE
    .\scripts\release.ps1 0.2.0 -DryRun
    Does everything except push, to see what would happen. Undo it with:
    git tag -d v0.2.0; git reset --hard HEAD~1
#>
param(
    [Parameter(Mandatory = $true, Position = 0)][string]$Version,
    # What is new: one or more short lines, each in quotes, with commas between them. The
    # display shows them next to the update.
    [string[]]$Notes = @(),
    # Commit and tag, but do not push.
    [switch]$DryRun
)

$ErrorActionPreference = "Stop"
Set-Location (Split-Path $PSScriptRoot -Parent)

# What to do next if it stops half-way; set once there is something to undo.
$script:afterwards = ""

function Stop-Release([string]$why) {
    Write-Host "Not released: $why" -ForegroundColor Red
    if ($script:afterwards) { Write-Host $script:afterwards }
    exit 1
}

function Invoke-Git {
    # git reports progress where errors go; only its exit code says whether it worked.
    $ErrorActionPreference = "Continue"
    $output = & git @args 2>&1 | ForEach-Object {
        if ($_ -is [System.Management.Automation.ErrorRecord]) { $_.Exception.Message } else { "$_" }
    }
    if ($LASTEXITCODE -ne 0) { Stop-Release ("git " + ($args -join " ") + " failed:`n" + ($output -join "`n")) }
    $output
}

$Version = $Version.TrimStart("v")
if ($Version -notmatch '^\d+\.\d+\.\d+(-[0-9A-Za-z]+(\.[0-9A-Za-z]+)*)?$') {
    Stop-Release "`"$Version`" is not a version number. Use 0.2.0 for a Stable update or 0.3.0-beta.1 for an Experimental one."
}
$tag = "v$Version"
$channel = if ($Version.Contains("-")) { "Experimental" } else { "Stable" }

if (Invoke-Git status --porcelain) {
    Stop-Release "there are changes that are not committed yet. Commit them first (git status shows them)."
}
if (Invoke-Git tag --list $tag) {
    Stop-Release "the tag $tag already exists. Each update needs a new version number."
}
if (-not $DryRun -and -not (Invoke-Git remote)) {
    Stop-Release "this project has no GitHub remote yet. Add one first: git remote add origin https://github.com/<you>/<name>.git"
}
$keyLines = Get-Content "deploy/update-key.pub" | Where-Object { $_.Trim() -and -not $_.Trim().StartsWith("#") }
if (-not $keyLines) {
    Stop-Release "there is no signing key yet. Make one first: cargo run -p homeview-system --example signing_key"
}

# The version lives in one place: [workspace.package] in Cargo.toml.
$utf8 = New-Object System.Text.UTF8Encoding($false)
$cargoPath = Join-Path (Get-Location) "Cargo.toml"
$cargo = [IO.File]::ReadAllText($cargoPath, $utf8)
$pattern = '(?s)(\[workspace\.package\].*?\r?\nversion\s*=\s*")([^"]+)(")'
$found = [regex]::Match($cargo, $pattern)
if (-not $found.Success) { Stop-Release "could not find the version in Cargo.toml." }
$old = $found.Groups[2].Value
if ($old -eq $Version) {
    Write-Host "Cargo.toml already says $Version."
} else {
    $cargo = [regex]::Replace($cargo, $pattern, { param($m) $m.Groups[1].Value + $Version + $m.Groups[3].Value })
    [IO.File]::WriteAllText($cargoPath, $cargo, $utf8)
    Write-Host "Version $old -> $Version"
}

# Makes sure it still builds, and brings Cargo.lock in line with the new number.
Write-Host "Checking that it builds..."
& cargo check --quiet -p homeview-ui
if ($LASTEXITCODE -ne 0) {
    Invoke-Git checkout -- Cargo.toml Cargo.lock | Out-Null
    Stop-Release "it does not build. The version number was put back."
}

if (Invoke-Git status --porcelain) {
    Invoke-Git commit --quiet --all --message "Homeview $Version" | Out-Null
}
$words = ($Notes -join "`n").Trim()
if (-not $words) { $words = "Homeview $Version" }
# The tag's message becomes the release notes that the display shows.
$notesFile = New-TemporaryFile
[IO.File]::WriteAllText($notesFile.FullName, $words + "`n", $utf8)
Invoke-Git tag --annotate $tag --cleanup=verbatim --file $notesFile.FullName | Out-Null
Remove-Item $notesFile.FullName

if ($DryRun) {
    Write-Host "Dry run: committed and tagged $tag ($channel), not pushed." -ForegroundColor Yellow
    Write-Host "Undo with: git tag -d $tag; git reset --hard HEAD~1"
    exit 0
}

$branch = (Invoke-Git rev-parse --abbrev-ref HEAD)
$script:afterwards = "The version is committed and tagged on this computer, but GitHub does not have it.`n" +
    "  To try again once that is sorted out:  git push origin $branch; git push origin $tag`n" +
    "  To undo it instead:                    git tag -d $tag; git reset --hard HEAD~1"
Invoke-Git push origin $branch | Out-Null
Invoke-Git push origin $tag | Out-Null

$remote = (Invoke-Git remote get-url origin) -replace '\.git$', '' -replace '^git@github\.com:', 'https://github.com/'
Write-Host "Pushed $tag ($channel)." -ForegroundColor Green
Write-Host "GitHub is now building it; that takes about a quarter of an hour:"
Write-Host "  $remote/actions"
Write-Host "When it is done the release is at:"
Write-Host "  $remote/releases/tag/$tag"