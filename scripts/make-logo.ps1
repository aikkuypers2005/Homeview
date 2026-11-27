<#
.SYNOPSIS
    Writes the Homeview logo as picture files, into assets/logo.

.DESCRIPTION
    The logo is a white house with a chimney and three slider holes, sitting on an app-icon
    shape filled with the Home Screen's cyan-to-rose glow. The display draws it itself from the
    same numbers in crates/homeview-ui/src/widgets/logo.rs; this script draws those numbers into
    files for everything else (the phone pages, the window's icon, GitHub).
    Keep the numbers in both files in sync.

    Writes homeview.svg, and homeview-1024.png, -256.png, -180.png and -32.png.
    Run it from anywhere:  .\scripts\make-logo.ps1
    Check the house shape against assets\logo\source.png:  .\scripts\make-logo.ps1 -Compare
#>
param(
    [switch]$Compare
)

$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing
$out = Join-Path (Split-Path $PSScriptRoot -Parent) "assets\logo"
New-Item -ItemType Directory -Force $out | Out-Null

# ---- Tile colours (same numbers as logo.rs) --------------------------------------------------
$outlinePower = 5.0                       # the outline is a superellipse, as an iOS icon's is
$sky = @(53, 214, 245)                    # #35D6F5
$rose = @(240, 72, 155)                   # #F0489B
$veil = @(61, 20, 120, 0.18)              # deepens the glow a little
$glowFrom = @(0.12, 0.0); $glowTo = @(0.88, 1.0)

# ---- House geometry in source.png (1024 x 1012) coordinates (same numbers as logo.rs) --------
$srcCx = 512.0                            # horizontal centre of symmetry
$srcCy = 504.35                           # midpoint between peak (261.7) and base (747.0)
$srcWidth = 524.8                         # full width across eaves (249.6 .. 774.4)
$houseWidthFraction = 0.62                # house spans 62% of the tile's width
$houseCenterYFraction = 0.49              # vertical centre sits 1% above the tile's centre

$eaveDx = 234.7                           # distance from centre to each eave cap centre
$eaveY = 512.0                            # y of each eave cap centre
$peakBy = 282.5                           # roof centerline apex y
$rEave = 27.7                             # eave cap radius (half roof thickness)
$rPeak = 45.0                             # rounded roof peak radius

$chimX0 = 633.0; $chimX1 = 726.0; $chimY0 = 316.0; $chimR = 18.0
$bodyX0 = 303.0; $bodyX1 = 721.0; $bodyY1 = 747.0; $bodyR = 36.0

# Each slider hole: @(trackX0, trackX1, trackY, trackR, knobX, knobY, knobR)
$sliders = @(
    @(377.4, 645.7, 503.9, 12.0, 465.2, 503.9, 31.2),
    @(377.4, 645.7, 584.6, 12.0, 569.3, 585.0, 31.2),
    @(377.4, 645.7, 664.7, 12.0, 485.4, 664.9, 31.3)
)

function Get-Outline([double]$size, [int]$steps) {
    $r = $size / 2.0
    for ($i = 0; $i -lt $steps; $i++) {
        $t = $i / $steps * 2.0 * [Math]::PI
        $c = [Math]::Cos($t); $s = [Math]::Sin($t)
        $x = [Math]::Sign($c) * [Math]::Pow([Math]::Abs($c), 2.0 / $outlinePower) * $r
        $y = [Math]::Sign($s) * [Math]::Pow([Math]::Abs($s), 2.0 / $outlinePower) * $r
        , @(($r + $x), ($r + $y))
    }
}

# Build step-by-step path commands (arcs and lines) for the house and the three slider holes.
# Passing scale=1, ox=0, oy=0 draws at source.png's size and position; tile placement scales to 62%.
function Get-HouseSubpaths([double]$scale, [double]$ox, [double]$oy) {
    $tx = { param($x) $ox + $x * $scale }
    $ty = { param($y) $oy + $y * $scale }
    $tr = { param($r) $r * $scale }
    $arc = { param($cx, $cy, $r, $a0, $a1)
        @{ Kind = "Arc"; Cx = (& $tx $cx); Cy = (& $ty $cy); R = (& $tr $r); A0 = $a0; A1 = $a1 }
    }
    $line = { param($x, $y)
        @{ Kind = "Line"; X = (& $tx $x); Y = (& $ty $y) }
    }

    $dx = $eaveDx
    $dy = $eaveY - $peakBy
    $len = [Math]::Sqrt($dx * $dx + $dy * $dy)
    $ux = $dx / $len
    $uy = $dy / $len
    $yApex = $peakBy - $rEave / $ux
    $peakCy = $yApex + $rPeak / $ux
    $angL = [Math]::Atan2(-$ux, -$uy)
    $angR = [Math]::Atan2(-$ux, $uy)

    $chimRoofLY = $yApex + ($chimX0 - $srcCx) * ($dy / $dx)
    $chimRoofRY = $yApex + ($chimX1 - $srcCx) * ($dy / $dx)

    $reCx = $srcCx + $eaveDx; $reCy = $eaveY
    $reInX = $reCx - $rEave * $uy; $reInY = $reCy + $rEave * $ux
    $bodyRTopY = $reInY - ($reInX - $bodyX1) * ($dy / $dx)

    $leCx = $srcCx - $eaveDx; $leCy = $eaveY
    $leInX = $leCx + $rEave * $uy; $leInY = $leCy + $rEave * $ux
    $bodyLTopY = $leInY - ($bodyX0 - $leInX) * ($dy / $dx)

    $pi = [Math]::PI
    $house = @(
        (& $arc $srcCx $peakCy $rPeak $angL $angR),
        (& $line $chimX0 $chimRoofLY),
        (& $line $chimX0 ($chimY0 + $chimR)),
        (& $arc ($chimX0 + $chimR) ($chimY0 + $chimR) $chimR $pi (1.5 * $pi)),
        (& $line ($chimX1 - $chimR) $chimY0),
        (& $arc ($chimX1 - $chimR) ($chimY0 + $chimR) $chimR (1.5 * $pi) (2.0 * $pi)),
        (& $line $chimX1 $chimRoofRY),
        (& $line ($reCx + $rEave * $uy) ($reCy - $rEave * $ux)),
        (& $arc $reCx $reCy $rEave $angR ($angR + $pi)),
        (& $line $bodyX1 $bodyRTopY),
        (& $line $bodyX1 ($bodyY1 - $bodyR)),
        (& $arc ($bodyX1 - $bodyR) ($bodyY1 - $bodyR) $bodyR 0.0 (0.5 * $pi)),
        (& $line ($bodyX0 + $bodyR) $bodyY1),
        (& $arc ($bodyX0 + $bodyR) ($bodyY1 - $bodyR) $bodyR (0.5 * $pi) $pi),
        (& $line $bodyX0 $bodyLTopY),
        (& $line ($leCx + $rEave * $uy) ($leCy + $rEave * $ux)),
        (& $arc $leCx $leCy $rEave ($angL - $pi) $angL)
    )

    $subpaths = @()
    $subpaths += , $house
    foreach ($s in $sliders) {
        $sx0 = $s[0]; $sx1 = $s[1]; $sy = $s[2]; $sr = $s[3]
        $kx = $s[4]; $ky = $s[5]; $kr = $s[6]
        $dyTop = ($sy - $sr) - $ky
        $dyBot = ($sy + $sr) - $ky
        $dxTop = [Math]::Sqrt($kr * $kr - $dyTop * $dyTop)
        $dxBot = [Math]::Sqrt($kr * $kr - $dyBot * $dyBot)
        $aTl = [Math]::Atan2($dyTop, -$dxTop)
        $aTr = [Math]::Atan2($dyTop, $dxTop)
        $aBr = [Math]::Atan2($dyBot, $dxBot)
        $aBl = [Math]::Atan2($dyBot, -$dxBot)

        $slider = @(
            (& $arc ($sx0 + $sr) $sy $sr (0.5 * $pi) (1.5 * $pi)),
            (& $line ($kx - $dxTop) ($sy - $sr)),
            (& $arc $kx $ky $kr $aTl $aTr),
            (& $line ($sx1 - $sr) ($sy - $sr)),
            (& $arc ($sx1 - $sr) $sy $sr (-0.5 * $pi) (0.5 * $pi)),
            (& $line ($kx + $dxBot) ($sy + $sr)),
            (& $arc $kx $ky $kr $aBr $aBl)
        )
        $subpaths += , $slider
    }
    return $subpaths
}

# ---- Shared formatters and path builders -----------------------------------------------------
$inv = [Globalization.CultureInfo]::InvariantCulture
function N([double]$value) { [Math]::Round($value, 2).ToString($inv) }
function Hex($c) { "#{0:X2}{1:X2}{2:X2}" -f $c[0], $c[1], $c[2] }

function ConvertTo-SvgSubpath($cmds) {
    $first = $cmds[0]
    $sx = $first.Cx + $first.R * [Math]::Cos($first.A0)
    $sy = $first.Cy + $first.R * [Math]::Sin($first.A0)
    $parts = New-Object System.Collections.Generic.List[string]
    $parts.Add("M$(N $sx) $(N $sy)")
    foreach ($cmd in $cmds) {
        if ($cmd.Kind -eq "Arc") {
            $ex = $cmd.Cx + $cmd.R * [Math]::Cos($cmd.A1)
            $ey = $cmd.Cy + $cmd.R * [Math]::Sin($cmd.A1)
            $r = N $cmd.R
            $large = if (($cmd.A1 - $cmd.A0) -gt [Math]::PI) { 1 } else { 0 }
            $parts.Add("A$r $r 0 $large 1 $(N $ex) $(N $ey)")
        } else {
            $parts.Add("L$(N $cmd.X) $(N $cmd.Y)")
        }
    }
    $parts.Add("Z")
    return ($parts -join "")
}

function Add-HouseToGraphicsPath([Drawing.Drawing2D.GraphicsPath]$path, $subpaths) {
    $rad2deg = 180.0 / [Math]::PI
    foreach ($cmds in $subpaths) {
        $path.StartFigure()
        $curX = $null; $curY = $null
        foreach ($cmd in $cmds) {
            if ($cmd.Kind -eq "Arc") {
                $r = $cmd.R
                $startDeg = $cmd.A0 * $rad2deg
                $sweepDeg = ($cmd.A1 - $cmd.A0) * $rad2deg
                $path.AddArc([float]($cmd.Cx - $r), [float]($cmd.Cy - $r), [float](2.0 * $r), [float](2.0 * $r), [float]$startDeg, [float]$sweepDeg)
                $curX = $cmd.Cx + $r * [Math]::Cos($cmd.A1)
                $curY = $cmd.Cy + $r * [Math]::Sin($cmd.A1)
            } else {
                if ($null -ne $curX) {
                    $path.AddLine([float]$curX, [float]$curY, [float]$cmd.X, [float]$cmd.Y)
                }
                $curX = $cmd.X; $curY = $cmd.Y
            }
        }
        $path.CloseFigure()
    }
}

function New-Color($c, [int]$alpha = 255) { [Drawing.Color]::FromArgb($alpha, $c[0], $c[1], $c[2]) }
function New-Point([double]$x, [double]$y) { New-Object Drawing.PointF ([float]$x), ([float]$y) }
function New-Glow([double]$size, $from, $to) {
    $brush = New-Object Drawing.Drawing2D.LinearGradientBrush (New-Point ($from[0] * $size) ($from[1] * $size)), (New-Point ($to[0] * $size) ($to[1] * $size)), (New-Color $sky), (New-Color $rose)
    # Past either end the colour carries on instead of starting again.
    $brush.WrapMode = [Drawing.Drawing2D.WrapMode]::TileFlipXY
    $brush
}

# ---- Optional comparison against assets/logo/source.png --------------------------------------
if ($Compare) {
    $srcPath = Join-Path $out "source.png"
    if (-not (Test-Path $srcPath)) { throw "Missing $srcPath" }

    $srcBmp = New-Object Drawing.Bitmap $srcPath
    $w = $srcBmp.Width; $h = $srcBmp.Height
    $drawnBmp = New-Object Drawing.Bitmap $w, $h, ([Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $dg = [Drawing.Graphics]::FromImage($drawnBmp)
    $dg.SmoothingMode = [Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $dg.PixelOffsetMode = [Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $dg.Clear([Drawing.Color]::Transparent)

    $housePath = New-Object Drawing.Drawing2D.GraphicsPath ([Drawing.Drawing2D.FillMode]::Alternate)
    Add-HouseToGraphicsPath $housePath (Get-HouseSubpaths 1.0 0.0 0.0)
    $dg.FillPath([Drawing.Brushes]::Black, $housePath)
    $dg.Dispose()

    $code = @"
using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;

public static class AlphaCompare {
    public static int[] Compare(Bitmap a, Bitmap b) {
        int w = a.Width, h = a.Height;
        Rectangle rect = new Rectangle(0, 0, w, h);
        BitmapData da = a.LockBits(rect, ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
        BitmapData db = b.LockBits(rect, ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
        byte[] ba = new byte[w * h * 4];
        byte[] bb = new byte[w * h * 4];
        Marshal.Copy(da.Scan0, ba, 0, ba.Length);
        Marshal.Copy(db.Scan0, bb, 0, bb.Length);
        a.UnlockBits(da);
        b.UnlockBits(db);

        int diff = 0, edgeDiff = 0;
        for (int y = 0; y < h; y++) {
            for (int x = 0; x < w; x++) {
                int idx = (y * w + x) * 4 + 3;
                if (Math.Abs((int)ba[idx] - (int)bb[idx]) > 127) {
                    diff++;
                    bool aOn = ba[idx] > 127;
                    bool nearEdge = false;
                    for (int dy = -2; dy <= 2 && !nearEdge; dy++) {
                        int ny = y + dy;
                        if (ny < 0 || ny >= h) continue;
                        for (int dx = -2; dx <= 2; dx++) {
                            int nx = x + dx;
                            if (nx < 0 || nx >= w) continue;
                            if ((ba[(ny * w + nx) * 4 + 3] > 127) != aOn) {
                                nearEdge = true;
                                break;
                            }
                        }
                    }
                    if (nearEdge) edgeDiff++;
                }
            }
        }
        return new int[] { diff, w * h, edgeDiff, diff - edgeDiff };
    }
}
"@
    if (-not ("AlphaCompare" -as [type])) {
        Add-Type -TypeDefinition $code -ReferencedAssemblies System.Drawing
    }
    $res = [AlphaCompare]::Compare($srcBmp, $drawnBmp)
    $srcBmp.Dispose()
    $drawnBmp.Dispose()
    $housePath.Dispose()

    $pct = $res[0] / $res[1] * 100.0
    Write-Output ("Comparison vs source.png ({0}x{1}): {2} / {3} points differ ({4:F4}%), edge={5}, interior={6}" -f $w, $h, $res[0], $res[1], $pct, $res[2], $res[3])
    return
}

# ---- homeview.svg ----------------------------------------------------------------------------
$S = 1024.0
$tileScale = $houseWidthFraction * $S / $srcWidth
$tileOx = 0.5 * $S - $srcCx * $tileScale
$tileOy = $houseCenterYFraction * $S - $srcCy * $tileScale
$tileSubpaths = Get-HouseSubpaths $tileScale $tileOx $tileOy

$points = Get-Outline $S 180
$tilePath = "M" + (($points | ForEach-Object { "$(N $_[0]) $(N $_[1])" }) -join "L") + "Z"
$houseD = ($tileSubpaths | ForEach-Object { ConvertTo-SvgSubpath $_ }) -join ""
$stops = "<stop offset=`"0`" stop-color=`"$(Hex $sky)`"/><stop offset=`"1`" stop-color=`"$(Hex $rose)`"/>"
$svg = @(
    "<svg xmlns=`"http://www.w3.org/2000/svg`" viewBox=`"0 0 1024 1024`" role=`"img`" aria-label=`"Homeview`">"
    "<defs>"
    "<linearGradient id=`"hv-glow`" gradientUnits=`"userSpaceOnUse`" x1=`"$(N ($glowFrom[0] * $S))`" y1=`"$(N ($glowFrom[1] * $S))`" x2=`"$(N ($glowTo[0] * $S))`" y2=`"$(N ($glowTo[1] * $S))`">$stops</linearGradient>"
    "</defs>"
    "<path d=`"$tilePath`" fill=`"url(#hv-glow)`"/>"
    "<path d=`"$tilePath`" fill=`"rgb($($veil[0]),$($veil[1]),$($veil[2]))`" fill-opacity=`"$($veil[3].ToString($inv))`"/>"
    "<path d=`"$houseD`" fill=`"#FFFFFF`" fill-rule=`"evenodd`"/>"
    "</svg>"
) -join "`n"
[IO.File]::WriteAllText((Join-Path $out "homeview.svg"), $svg + "`n", (New-Object Text.UTF8Encoding($false)))

# ---- The PNG files ---------------------------------------------------------------------------
# Drawn once, large, then made smaller: small sizes come out smoother that way.
$master = New-Object Drawing.Bitmap 1024, 1024, ([Drawing.Imaging.PixelFormat]::Format32bppArgb)
$g = [Drawing.Graphics]::FromImage($master)
$g.SmoothingMode = [Drawing.Drawing2D.SmoothingMode]::AntiAlias
$g.PixelOffsetMode = [Drawing.Drawing2D.PixelOffsetMode]::HighQuality
$g.Clear([Drawing.Color]::Transparent)

$shape = New-Object Drawing.Drawing2D.GraphicsPath
$shape.AddPolygon([Drawing.PointF[]]@(Get-Outline $S 720 | ForEach-Object { New-Point $_[0] $_[1] }))
$g.FillPath((New-Glow $S $glowFrom $glowTo), $shape)
$g.FillPath((New-Object Drawing.SolidBrush (New-Color $veil ([int][Math]::Round($veil[3] * 255)))), $shape)

$housePath = New-Object Drawing.Drawing2D.GraphicsPath ([Drawing.Drawing2D.FillMode]::Alternate)
Add-HouseToGraphicsPath $housePath $tileSubpaths
$g.FillPath([Drawing.Brushes]::White, $housePath)
$housePath.Dispose()
$shape.Dispose()
$g.Dispose()

foreach ($size in 1024, 256, 180, 32) {
    $file = Join-Path $out "homeview-$size.png"
    if ($size -eq 1024) {
        $master.Save($file, [Drawing.Imaging.ImageFormat]::Png)
    } else {
        $small = New-Object Drawing.Bitmap $size, $size, ([Drawing.Imaging.PixelFormat]::Format32bppArgb)
        $sg = [Drawing.Graphics]::FromImage($small)
        $sg.InterpolationMode = [Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
        $sg.PixelOffsetMode = [Drawing.Drawing2D.PixelOffsetMode]::HighQuality
        $sg.CompositingQuality = [Drawing.Drawing2D.CompositingQuality]::HighQuality
        $sg.Clear([Drawing.Color]::Transparent)
        $attributes = New-Object Drawing.Imaging.ImageAttributes
        $attributes.SetWrapMode([Drawing.Drawing2D.WrapMode]::TileFlipXY)   # no dark fringe at the edges
        $sg.DrawImage($master, (New-Object Drawing.Rectangle 0, 0, $size, $size), 0, 0, 1024, 1024, [Drawing.GraphicsUnit]::Pixel, $attributes)
        $sg.Dispose()
        $small.Save($file, [Drawing.Imaging.ImageFormat]::Png)
        $small.Dispose()
    }
}
$master.Dispose()
Get-ChildItem $out | ForEach-Object { "{0,8} bytes  assets\logo\{1}" -f $_.Length, $_.Name }
