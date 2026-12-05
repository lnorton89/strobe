<#
.SYNOPSIS
    Reads a probe scene's strip chart out of a capture and writes a CSV: one
    line per column (frame), one field per row, values 0..1 from the red
    channel, or NA where the pixel is magenta. README.md lists each probe's
    rows.
.EXAMPLE
    .\read-strip.ps1 -Png env-1.png -Rows 8 -Out env-1.csv
#>
param(
    [Parameter(Mandatory = $true)][string]$Png,
    [Parameter(Mandatory = $true)][int]$Rows,
    [Parameter(Mandatory = $true)][string]$Out,
    [int]$Cols = 256
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$bmp = New-Object System.Drawing.Bitmap (Resolve-Path $Png).Path
$lines = New-Object System.Collections.Generic.List[string]
$lines.Add('col,' + ((0..($Rows - 1) | ForEach-Object { "r$_" }) -join ','))
for ($c = 0; $c -lt $Cols; $c++) {
    $x = [int][Math]::Floor(($c + 0.5) / $Cols * $bmp.Width)
    $fields = @("$c")
    for ($r = 0; $r -lt $Rows; $r++) {
        $y = [int][Math]::Floor(($r + 0.5) / $Rows * $bmp.Height)
        $p = $bmp.GetPixel($x, $y)
        if ($p.R -gt 200 -and $p.G -lt 50 -and $p.B -gt 200) { $fields += 'NA' }
        else { $fields += ('{0:0.0000}' -f ($p.R / 255.0)) }
    }
    $lines.Add($fields -join ',')
}
$bmp.Dispose()
Set-Content -Path $Out -Value $lines -Encoding ascii
Write-Host "wrote $Out ($Cols columns x $Rows rows)"
