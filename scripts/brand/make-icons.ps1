# Regenerates the DiscoDesk app icon set from the source artwork.
#
#   powershell -File scripts/brand/make-icons.ps1
#
# Input:  Icons and Style/DiscoDesk_main_icon.png
# Output: apps/discodesk-studio/src-tauri/icons/{32x32,128x128,128x128@2x,icon}.png,
#         icon.ico, and the in-app logo mark under apps/discodesk-studio/public/.
#
# The source is 420x448, so it is centred on a square near-black canvas before scaling.
# No image content is redrawn; only padding and bicubic resampling are applied.

[CmdletBinding()]
param(
    [string]$Source,
    [string]$IconsDir,
    [string]$PublicDir
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
if (-not $Source) { $Source = Join-Path $root 'Icons and Style\DiscoDesk_main_icon.png' }
if (-not $IconsDir) { $IconsDir = Join-Path $root 'apps\discodesk-studio\src-tauri\icons' }
if (-not $PublicDir) { $PublicDir = Join-Path $root 'apps\discodesk-studio\public' }
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Collections.Generic;
using System.IO;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;

public static class DiscoDeskIcons {
    public static Bitmap Square(string path) {
        using (var source = new Bitmap(path)) {
            int side = Math.Max(source.Width, source.Height);
            var canvas = new Bitmap(side, side, PixelFormat.Format32bppArgb);
            using (var g = Graphics.FromImage(canvas)) {
                g.Clear(Color.Black);
                g.InterpolationMode = InterpolationMode.HighQualityBicubic;
                g.PixelOffsetMode = PixelOffsetMode.HighQuality;
                g.CompositingQuality = CompositingQuality.HighQuality;
                g.DrawImage(source, (side - source.Width) / 2, (side - source.Height) / 2,
                    source.Width, source.Height);
            }
            return canvas;
        }
    }

    public static byte[] Png(Bitmap master, int size) {
        using (var scaled = new Bitmap(size, size, PixelFormat.Format32bppArgb))
        using (var g = Graphics.FromImage(scaled))
        using (var stream = new MemoryStream()) {
            g.InterpolationMode = InterpolationMode.HighQualityBicubic;
            g.PixelOffsetMode = PixelOffsetMode.HighQuality;
            g.CompositingQuality = CompositingQuality.HighQuality;
            g.DrawImage(master, 0, 0, size, size);
            scaled.Save(stream, ImageFormat.Png);
            return stream.ToArray();
        }
    }

    // ICO container with PNG-compressed entries: every supported Windows release reads it.
    public static void Ico(Bitmap master, int[] sizes, string path) {
        var frames = new List<byte[]>();
        foreach (var size in sizes) frames.Add(Png(master, size));
        using (var writer = new BinaryWriter(File.Create(path))) {
            writer.Write((ushort)0);
            writer.Write((ushort)1);
            writer.Write((ushort)sizes.Length);
            int offset = 6 + 16 * sizes.Length;
            for (int i = 0; i < sizes.Length; i++) {
                int size = sizes[i];
                writer.Write((byte)(size >= 256 ? 0 : size));
                writer.Write((byte)(size >= 256 ? 0 : size));
                writer.Write((byte)0);
                writer.Write((byte)0);
                writer.Write((ushort)1);
                writer.Write((ushort)32);
                writer.Write((uint)frames[i].Length);
                writer.Write((uint)offset);
                offset += frames[i].Length;
            }
            foreach (var frame in frames) writer.Write(frame);
        }
    }
}
"@ -ReferencedAssemblies 'System.Drawing'

if (-not (Test-Path -LiteralPath $Source)) { throw "missing source icon: $Source" }
New-Item -ItemType Directory -Force -Path $IconsDir, $PublicDir | Out-Null

$master = [DiscoDeskIcons]::Square($Source)
Write-Host ("source {0} -> {1}x{1} canvas" -f (Split-Path -Leaf $Source), $master.Width)

foreach ($target in @(
        @{ Name = '32x32.png'; Size = 32 },
        @{ Name = '128x128.png'; Size = 128 },
        @{ Name = '128x128@2x.png'; Size = 256 },
        @{ Name = 'icon.png'; Size = 512 }
    )) {
    $bytes = [DiscoDeskIcons]::Png($master, $target.Size)
    [System.IO.File]::WriteAllBytes((Join-Path $IconsDir $target.Name), $bytes)
    Write-Host ("  {0,-16} {1,4}px {2,7} bytes" -f $target.Name, $target.Size, $bytes.Length)
}

[DiscoDeskIcons]::Ico($master, [int[]]@(16, 24, 32, 48, 64, 128, 256), (Join-Path $IconsDir 'icon.ico'))
Write-Host ("  icon.ico         7 sizes {0,7} bytes" -f (Get-Item (Join-Path $IconsDir 'icon.ico')).Length)

[System.IO.File]::WriteAllBytes((Join-Path $PublicDir 'brand-icon.png'), [DiscoDeskIcons]::Png($master, 128))
[System.IO.File]::WriteAllBytes((Join-Path $PublicDir 'brand-icon@2x.png'), [DiscoDeskIcons]::Png($master, 256))
Write-Host '  public/brand-icon.png and @2x written'
$master.Dispose()
