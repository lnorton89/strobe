<#
.SYNOPSIS
    Sends one OSC message with a single float argument over UDP, for driving
    Synesthesia's OSC input (default port 6000) from the probes (README.md).
.EXAMPLE
    .\send-osc.ps1 -Address /controls/scene/step_level -Value 1
#>
param(
    [Parameter(Mandatory = $true)][string]$Address,
    [Parameter(Mandatory = $true)][float]$Value,
    [string]$HostName = '127.0.0.1',
    [int]$Port = 6000
)
$ErrorActionPreference = 'Stop'
function ConvertTo-OscString([string]$s) {
    $b = [System.Text.Encoding]::ASCII.GetBytes($s)
    $pad = 4 - ($b.Length % 4)
    return $b + (New-Object byte[] $pad)
}
$f = [BitConverter]::GetBytes([single]$Value)
if ([BitConverter]::IsLittleEndian) { [Array]::Reverse($f) }
[byte[]]$packet = (ConvertTo-OscString $Address) + (ConvertTo-OscString ',f') + $f
$udp = New-Object System.Net.Sockets.UdpClient
try { [void]$udp.Send($packet, $packet.Length, $HostName, $Port) } finally { $udp.Close() }
Write-Host "sent $Address $Value to ${HostName}:$Port"
