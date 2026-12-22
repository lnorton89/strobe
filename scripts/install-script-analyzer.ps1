<#
.SYNOPSIS
  Installs the pinned PSScriptAnalyzer for Windows PowerShell 5.1 (D541).
.DESCRIPTION
  The package straight from the gallery, checked by hash, into the per-user
  module folder: about 2 s where Install-Module's NuGet bootstrap took 108
  (D544). One failed download used to fail CI's whole Windows job, so it is
  tried -Attempts times, waiting longer each time. When every attempt fails,
  or the file is not the pinned one, the script fails (D1162).
#>
param(
    [string]$Source = 'https://www.powershellgallery.com/api/v2/package/PSScriptAnalyzer/1.25.0',
    [int]$Attempts = 5,
    [int]$DelaySeconds = 5
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$version = '1.25.0'
$pinned = '14E634C828EB98EFB9F40B2918BA90F139ED5ECCDF663A2A747736D996995D60'

$zip = Join-Path ([IO.Path]::GetTempPath()) "psscriptanalyzer-$PID.zip"
for ($attempt = 1; ; $attempt++) {
    try {
        Invoke-WebRequest -UseBasicParsing -Uri $Source -OutFile $zip -TimeoutSec 60
        # A cut-off download is a failed one: another attempt may be whole.
        $hash = (Get-FileHash $zip -Algorithm SHA256).Hash
        if ($hash -ne $pinned) { throw "PSScriptAnalyzer $version has SHA-256 $hash, not the pinned one" }
        break
    }
    catch {
        if ($attempt -ge $Attempts) { throw }
        $wait = $DelaySeconds * $attempt
        Write-Host "attempt $attempt of ${Attempts}: $($_.Exception.Message); again in $wait s"
        Start-Sleep -Seconds $wait
    }
}
$modules = Join-Path ([Environment]::GetFolderPath('MyDocuments')) "WindowsPowerShell\Modules\PSScriptAnalyzer\$version"
Expand-Archive $zip -DestinationPath $modules -Force
Remove-Item $zip
Import-Module PSScriptAnalyzer -RequiredVersion $version
(Get-Module PSScriptAnalyzer).Version.ToString()
