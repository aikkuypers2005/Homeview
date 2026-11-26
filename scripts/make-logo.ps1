<#
.SYNOPSIS
    Writes the Homeview logo as picture files, into assets/logo.

.DESCRIPTION
    The logo is a house with a view: a white house holding a screen that shows the glow of
    the Home Screen, on an app-icon shape in the same colours. The display draws it itself
    from the numbers in crates/homeview-ui/src/widgets/logo.rs; this script draws the same
    numbers into files for everything else (the phone pages, the window's icon, GitHub).
    Change the logo in both places.

    Writes homeview.svg, and homeview-1024.png, -256.png, -180.png and -32.png.
    Run it from anywhere:  .\scripts\make-logo.ps1
#>
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing
$out = Join-Path (Split-Path $PSScriptRoot -Parent) "assets\logo"
New-Item -ItemType Directory -Force $out | Out-Null

# ---- The logo, as fractions of its size (the same numbers as logo.rs) ----------------------
$outlinePower = 5.0                       # the outline is a superellipse, as an iOS icon's is
$sky = @(53, 214, 245)                    # #35D6F5
$rose = @(240, 72, 155)                   # #F0489B
$screenColor = @(22, 22, 28)              # #16161C
$veil = @(61, 20, 120, 0.18)              # deepens the glow a little
$glowFrom = @(0.12, 0.0); $glowTo = @(0.88, 1.0)
$house = @(@(0.50, 0.245), @(0.775, 0.475), @(0.775, 0.745), @(0.225, 0.745), @(0.225, 0.475))
$houseRounding = 0.085                    # width of the round pen that softens its corners
$screen = @(0.315, 0.47, 0.37, 0.225, 0.04)       # x, y, width, height, corner
$view = @(0.345, 0.50, 0.31, 0.165, 0.025)
$viewFrom = @(0.345, 0.52); $viewTo = @(0.655, 0.645)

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

# ---- homeview.svg ----------------------------------------------------------------------------
$inv = [Globalization.CultureInfo]::InvariantCulture
function N([double]$value) { [Math]::Round($value, 1).ToString($inv) }
function Hex($c) { "#{0:X2}{1:X2}{2:X2}" -f $c[0], $c[1], $c[2] }
$S = 1024.0
$points = Get-Outline $S 180
$path = "M" + (($points | ForEach-Object { "$(N $_[0]) $(N $_[1])" }) -join "L") + "Z"
$housePoints = ($house | ForEach-Object { "$(N ($_[0] * $S)),$(N ($_[1] * $S))" }) -join " "
$stops = "<stop offset=`"0`" stop-color=`"$(Hex $sky)`"/><stop offset=`"1`" stop-color=`"$(Hex $rose)`"/>"
$svg = @(
    "<svg xmlns=`"http://www.w3.org/2000/svg`" viewBox=`"0 0 1024 1024`" role=`"img`" aria-label=`"Homeview`">"
    "<defs>"
    "<linearGradient id=`"hv-glow`" gradientUnits=`"userSpaceOnUse`" x1=`"$(N ($glowFrom[0] * $S))`" y1=`"$(N ($glowFrom[1] * $S))`" x2=`"$(N ($glowTo[0] * $S))`" y2=`"$(N ($glowTo[1] * $S))`">$stops</linearGradient>"
    "<linearGradient id=`"hv-view`" gradientUnits=`"userSpaceOnUse`" x1=`"$(N ($viewFrom[0] * $S))`" y1=`"$(N ($viewFrom[1] * $S))`" x2=`"$(N ($viewTo[0] * $S))`" y2=`"$(N ($viewTo[1] * $S))`">$stops</linearGradient>"
    "</defs>"
    "<path d=`"$path`" fill=`"url(#hv-glow)`"/>"
    "<path d=`"$path`" fill=`"rgb($($veil[0]),$($veil[1]),$($veil[2]))`" fill-opacity=`"$($veil[3].ToString($inv))`"/>"
    "<polygon points=`"$housePoints`" fill=`"#FFFFFF`" stroke=`"#FFFFFF`" stroke-width=`"$(N ($houseRounding * $S))`" stroke-linejoin=`"round`"/>"
    "<rect x=`"$(N ($screen[0] * $S))`" y=`"$(N ($screen[1] * $S))`" width=`"$(N ($screen[2] * $S))`" height=`"$(N ($screen[3] * $S))`" rx=`"$(N ($screen[4] * $S))`" fill=`"$(Hex $screenColor)`"/>"
    "<rect x=`"$(N ($view[0] * $S))`" y=`"$(N ($view[1] * $S))`" width=`"$(N ($view[2] * $S))`" height=`"$(N ($view[3] * $S))`" rx=`"$(N ($view[4] * $S))`" fill=`"url(#hv-view)`"/>"
    "</svg>"
) -join "`n"
[IO.File]::WriteAllText((Join-Path $out "homeview.svg"), $svg + "`n", (New-Object Text.UTF8Encoding($false)))

# ---- The PNG files ---------------------------------------------------------------------------
function New-Color($c, [int]$alpha = 255) { [Drawing.Color]::FromArgb($alpha, $c[0], $c[1], $c[2]) }
function New-Point([double]$x, [double]$y) { New-Object Drawing.PointF ([float]$x), ([float]$y) }
function New-Glow([double]$size, $from, $to) {
    $brush = New-Object Drawing.Drawing2D.LinearGradientBrush (New-Point ($from[0] * $size) ($from[1] * $size)), (New-Point ($to[0] * $size) ($to[1] * $size)), (New-Color $sky), (New-Color $rose)
    # Past either end the colour carries on instead of starting again.
    $brush.WrapMode = [Drawing.Drawing2D.WrapMode]::TileFlipXY
    $brush
}
function New-RoundRect([double]$size, $r) {
    $x = $r[0] * $size; $y = $r[1] * $size; $w = $r[2] * $size; $h = $r[3] * $size; $d = 2 * $r[4] * $size
    $p = New-Object Drawing.Drawing2D.GraphicsPath
    $p.AddArc([float]$x, [float]$y, [float]$d, [float]$d, 180, 90)
    $p.AddArc([float]($x + $w - $d), [float]$y, [float]$d, [float]$d, 270, 90)
    $p.AddArc([float]($x + $w - $d), [float]($y + $h - $d), [float]$d, [float]$d, 0, 90)
    $p.AddArc([float]$x, [float]($y + $h - $d), [float]$d, [float]$d, 90, 90)
    $p.CloseFigure(); $p
}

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

$white = New-Object Drawing.SolidBrush ([Drawing.Color]::White)
$housePath = New-Object Drawing.Drawing2D.GraphicsPath
$housePath.AddPolygon([Drawing.PointF[]]@($house | ForEach-Object { New-Point ($_[0] * $S) ($_[1] * $S) }))
$g.FillPath($white, $housePath)
$pen = New-Object Drawing.Pen $white, ([float]($houseRounding * $S))
$pen.LineJoin = [Drawing.Drawing2D.LineJoin]::Round
$g.DrawPath($pen, $housePath)

$g.FillPath((New-Object Drawing.SolidBrush (New-Color $screenColor)), (New-RoundRect $S $screen))
$g.FillPath((New-Glow $S $viewFrom $viewTo), (New-RoundRect $S $view))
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
