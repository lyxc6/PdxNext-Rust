# Generates the PdxNext app icon from vector geometry:
#   src/assets/pdxnext.png   512 px transparent preview
#   src/assets/pdxnext.ico   16/20/24/32/40/48/64/128/256
#
# The mark is a blue-violet rounded square with transparent corners and a
# bold white geometric P whose upper counter is a right-facing play triangle.
param(
    [string]$RepoRoot = (Split-Path -Parent $PSScriptRoot)
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing

$assets = Join-Path $RepoRoot 'src\assets'
New-Item -ItemType Directory -Force -Path $assets | Out-Null

$master = 2048
$canvas = New-Object System.Drawing.Bitmap $master, $master, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
$g = [System.Drawing.Graphics]::FromImage($canvas)
$g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
$g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
$g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
$g.CompositingQuality = [System.Drawing.Drawing2D.CompositingQuality]::HighQuality
$g.Clear([System.Drawing.Color]::Transparent)

$s = [float]$master
$margin = $s * 0.035
$side = $s - 2 * $margin
$radius = $side * 0.235

# Rounded-square plate with a soft blue -> violet gradient.
$plate = New-Object System.Drawing.Drawing2D.GraphicsPath
$d = $radius * 2
$plate.AddArc($margin, $margin, $d, $d, 180, 90)
$plate.AddArc($margin + $side - $d, $margin, $d, $d, 270, 90)
$plate.AddArc($margin + $side - $d, $margin + $side - $d, $d, $d, 0, 90)
$plate.AddArc($margin, $margin + $side - $d, $d, $d, 90, 90)
$plate.CloseFigure()
$gradient = New-Object System.Drawing.Drawing2D.LinearGradientBrush(
    (New-Object System.Drawing.PointF($margin, $margin)),
    (New-Object System.Drawing.PointF(($margin + $side), ($margin + $side))),
    [System.Drawing.Color]::FromArgb(255, 77, 107, 254),
    [System.Drawing.Color]::FromArgb(255, 123, 92, 250)
)
$g.FillPath($gradient, $plate)

# Bold geometric P. Coordinates are normalized to the plate.
function Px([double]$n) { return [float]($margin + $n * $side) }

$p = New-Object System.Drawing.Drawing2D.GraphicsPath
$p.FillMode = [System.Drawing.Drawing2D.FillMode]::Alternate
$p.StartFigure()
$p.AddLine((Px 0.30), (Px 0.18), (Px 0.52), (Px 0.18))
$p.AddBezier((Px 0.52), (Px 0.18), (Px 0.67), (Px 0.18), (Px 0.74), (Px 0.26), (Px 0.74), (Px 0.37))
$p.AddBezier((Px 0.74), (Px 0.37), (Px 0.74), (Px 0.48), (Px 0.67), (Px 0.56), (Px 0.52), (Px 0.56))
$p.AddLine((Px 0.46), (Px 0.56), (Px 0.46), (Px 0.82))
$p.AddLine((Px 0.46), (Px 0.82), (Px 0.30), (Px 0.82))
$p.CloseFigure()
# Counter of the bowl: the negative space is the play triangle.
$p.StartFigure()
$p.AddLine((Px 0.49), (Px 0.28), (Px 0.49), (Px 0.46))
$p.AddLine((Px 0.49), (Px 0.46), (Px 0.64), (Px 0.37))
$p.CloseFigure()
$white = New-Object System.Drawing.SolidBrush ([System.Drawing.Color]::White)
$g.FillPath($white, $p)

$g.Dispose()

# 512 px transparent preview.
function Resize([System.Drawing.Bitmap]$source, [int]$size) {
    $bmp = New-Object System.Drawing.Bitmap $size, $size, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $graphics = [System.Drawing.Graphics]::FromImage($bmp)
    $graphics.CompositingMode = [System.Drawing.Drawing2D.CompositingMode]::SourceCopy
    $graphics.CompositingQuality = [System.Drawing.Drawing2D.CompositingQuality]::HighQuality
    $graphics.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $graphics.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $graphics.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
    $graphics.DrawImage($source, 0, 0, $size, $size)
    $graphics.Dispose()
    return $bmp
}

$preview = Resize $canvas 512
$preview.Save((Join-Path $assets 'pdxnext.png'), [System.Drawing.Imaging.ImageFormat]::Png)
$preview.Dispose()

# Multi-size ICO. Small sizes are stored as 32bpp DIBs, 256 as PNG.
$sizes = @(16, 20, 24, 32, 40, 48, 64, 128, 256)
$images = @()
foreach ($size in $sizes) {
    $bmp = Resize $canvas $size
    if ($size -ge 256) {
        $stream = New-Object System.IO.MemoryStream
        $bmp.Save($stream, [System.Drawing.Imaging.ImageFormat]::Png)
        $payload = $stream.ToArray()
        $stream.Dispose()
    } else {
        $rect = New-Object System.Drawing.Rectangle 0, 0, $size, $size
        $data = $bmp.LockBits($rect, [System.Drawing.Imaging.ImageLockMode]::ReadOnly, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
        $stride = $data.Stride
        $raw = New-Object byte[] ($stride * $size)
        [System.Runtime.InteropServices.Marshal]::Copy($data.Scan0, $raw, 0, $raw.Length)
        $bmp.UnlockBits($data)
        $maskStride = [int]([Math]::Floor(($size + 31) / 32) * 4)
        $stream = New-Object System.IO.MemoryStream
        $writer = New-Object System.IO.BinaryWriter $stream
        # BITMAPINFOHEADER: height is doubled to cover the XOR image and mask.
        $writer.Write([uint32]40)
        $writer.Write([int32]$size)
        $writer.Write([int32]($size * 2))
        $writer.Write([uint16]1)
        $writer.Write([uint16]32)
        $writer.Write([uint32]0)
        $writer.Write([uint32]($size * $size * 4))
        $writer.Write([int32]0)
        $writer.Write([int32]0)
        $writer.Write([uint32]0)
        $writer.Write([uint32]0)
        for ($y = $size - 1; $y -ge 0; $y--) {
            $writer.Write($raw, $y * $stride, $size * 4)
        }
        $writer.Write((New-Object byte[] ($maskStride * $size)))
        $writer.Flush()
        $payload = $stream.ToArray()
        $writer.Dispose()
        $stream.Dispose()
    }
    $bmp.Dispose()
    $images += [pscustomobject]@{ Size = $size; Payload = $payload }
}

$ico = New-Object System.IO.MemoryStream
$w = New-Object System.IO.BinaryWriter $ico
$w.Write([uint16]0)
$w.Write([uint16]1)
$w.Write([uint16]$images.Count)
$offset = 6 + 16 * $images.Count
foreach ($image in $images) {
    $dim = if ($image.Size -ge 256) { 0 } else { $image.Size }
    $w.Write([byte]$dim)
    $w.Write([byte]$dim)
    $w.Write([byte]0)
    $w.Write([byte]0)
    $w.Write([uint16]1)
    $w.Write([uint16]32)
    $w.Write([uint32]$image.Payload.Length)
    $w.Write([uint32]$offset)
    $offset += $image.Payload.Length
}
foreach ($image in $images) { $w.Write($image.Payload) }
$w.Flush()
[System.IO.File]::WriteAllBytes((Join-Path $assets 'pdxnext.ico'), $ico.ToArray())
$w.Dispose()
$ico.Dispose()
$canvas.Dispose()

Write-Output "wrote $assets\pdxnext.png and $assets\pdxnext.ico ($($images.Count) sizes)"
