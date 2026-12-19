# Builds ANGLE from Google's source at the commit scripts\angle-build.json
# pins, and packs the files Strobe ships beside strobe.exe into one zip
# (D972). It is what .github\workflows\angle.yml runs; it also runs on a
# Windows machine with Visual Studio 2022 (the C++ workload) and the Windows
# 10/11 SDK 10.0.26100.
#
#   powershell -ExecutionPolicy Bypass -File scripts\build-angle.ps1 -WorkDir C:\ab -OutDir C:\ab\out
#
# Needs git and about 15 GB of disk. -WorkDir should be a short path, because
# Chromium's build tree has long ones. It prints the zip's SHA-256, the value
# for "archive_sha256" in scripts\native-deps.json, and each packed file's
# own SHA-256.
#
# ANGLE publishes no binaries, and Electron 44+ and Chrome link ANGLE into
# their own binaries instead of shipping libEGL.dll and libGLESv2.dll, so
# this is the one source of them (D972, which also lists the alternatives).
#
# The tree builds with Chromium's own clang, which gclient downloads, against
# the Visual Studio and SDK already installed (DEPOT_TOOLS_WIN_TOOLCHAIN=0,
# since Google's packaged toolchain is for Googlers). Three build files name
# an SDK newer than the ones installed, so they are edited in the checkout
# (never in this repository):
#   - build\vs_toolchain.py and build\toolchain\win\setup_toolchain.py name
#     SDK 10.0.28000.0; they are pointed at the installed 10.0.26100.0.
#   - build\vs_toolchain.py wants the SDK's debugging tools to copy
#     dbghelp.dll into the build folder; nothing Strobe ships needs them.
#   - build\config\win\BUILD.gn sets NTDDI_VERSION to NTDDI_WIN11_BR, which
#     only the 28000 SDK defines; it becomes NTDDI_WIN11_GE.
# An edit that no longer matches fails the build instead of passing silently.

param(
    [Parameter(Mandatory = $true)][string]$WorkDir,
    [Parameter(Mandatory = $true)][string]$OutDir,
    # Parallel compile jobs; 0 lets ninja choose.
    [int]$Jobs = 0
)

$ErrorActionPreference = "Stop"
$Recipe = Get-Content (Join-Path $PSScriptRoot "angle-build.json") -Raw | ConvertFrom-Json
$Name = "strobe-angle-$($Recipe.milestone)-$($Recipe.commit.Substring(0, 8))-win-x64"

function Invoke-Checked {
    param([string]$What, [scriptblock]$Command)
    & $Command
    if ($LASTEXITCODE -ne 0) { throw "$What failed with exit code $LASTEXITCODE" }
}

function Edit-File {
    param([string]$Path, [string]$Old, [string]$New)
    # .NET resolves a relative path against the process's folder, not Push-Location's.
    $Path = Join-Path $Src $Path
    $Text = [System.IO.File]::ReadAllText($Path)
    if (-not $Text.Contains($Old)) { throw "$Path no longer contains the text this script edits: $Old" }
    [System.IO.File]::WriteAllText($Path, $Text.Replace($Old, $New))
}

New-Item -ItemType Directory -Force -Path $WorkDir, $OutDir | Out-Null
$WorkDir = (Resolve-Path $WorkDir).Path
$OutDir = (Resolve-Path $OutDir).Path

# depot_tools, at the pinned commit: gclient, and the gn and ninja launchers.
$Depot = Join-Path $WorkDir "depot_tools"
if (-not (Test-Path (Join-Path $Depot ".git"))) {
    Invoke-Checked "clone depot_tools" { git init -q $Depot }
    Invoke-Checked "add depot_tools remote" { git -C $Depot remote add origin https://chromium.googlesource.com/chromium/tools/depot_tools.git }
}
Invoke-Checked "fetch depot_tools" { git -C $Depot fetch -q --depth 1 origin $Recipe.depot_tools }
Invoke-Checked "check out depot_tools" { git -C $Depot checkout -q FETCH_HEAD }

# ANGLE, at the pinned commit.
$Src = Join-Path $WorkDir "angle"
if (-not (Test-Path (Join-Path $Src ".git"))) {
    New-Item -ItemType Directory -Force -Path $Src | Out-Null
    Invoke-Checked "init angle" { git -C $Src init -q }
}
Invoke-Checked "fetch angle" { git -C $Src fetch -q --depth 1 https://chromium.googlesource.com/angle/angle $Recipe.commit }
Invoke-Checked "check out angle" { git -C $Src checkout -q -f FETCH_HEAD }
$Head = (git -C $Src rev-parse HEAD).Trim()
if ($Head -ne $Recipe.commit) { throw "checked out $Head, not the pinned $($Recipe.commit)" }

$env:PATH = "$Depot;$env:PATH"
$env:DEPOT_TOOLS_WIN_TOOLCHAIN = "0"
$env:DEPOT_TOOLS_UPDATE = "0"
$env:GYP_MSVS_VERSION = "2022"
$VsRoot = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (-not $VsRoot) { throw "Visual Studio with the C++ tools was not found" }
$env:GYP_MSVS_OVERRIDE_PATH = $VsRoot

@'
solutions = [
  { "name": ".", "url": "https://chromium.googlesource.com/angle/angle.git", "deps_file": "DEPS", "managed": False, "custom_deps": {}, "custom_vars": {}, },
]
'@ | Set-Content -Path (Join-Path $Src ".gclient") -Encoding ascii
Push-Location $Src
try {
    # The sync's last hook (Siso's remote-execution setup) can fail or hang
    # away from Google's network and a ninja build does not need it, so the
    # sync is judged by what it must have produced.
    & cmd /c "gclient sync --no-history --shallow --reset --force -j6"
    foreach ($Needed in @("third_party\llvm-build\Release+Asserts\bin\clang-cl.exe", "buildtools\win\gn.exe", "third_party\ninja\ninja.exe")) {
        if (-not (Test-Path $Needed)) { throw "gclient sync did not produce $Needed" }
    }

    Edit-File "build\vs_toolchain.py" "SDK_VERSION = '10.0.28000.0'" "SDK_VERSION = '10.0.26100.0'"
    Edit-File "build\toolchain\win\setup_toolchain.py" "SDK_VERSION = '10.0.28000.0'" "SDK_VERSION = '10.0.26100.0'"
    Edit-File "build\config\win\BUILD.gn" "NTDDI_WIN11_BR" "NTDDI_WIN11_GE"
    $Py = [System.IO.File]::ReadAllText((Join-Path $Src "build\vs_toolchain.py"))
    $Marker = "    msdia140.dll is needed for tools like symupload.exe and dump_syms.exe. In`n    SDK version 10.0.28000+, it's also needed for dbghelp.dll.`n    `"`"`"`n"
    if (-not $Py.Replace("`r`n", "`n").Contains($Marker)) { throw "build\vs_toolchain.py's _CopyDebugger changed" }
    [System.IO.File]::WriteAllText((Join-Path $Src "build\vs_toolchain.py"), $Py.Replace("`r`n", "`n").Replace($Marker, $Marker + "    return`n"))

    $Out = "out\Release"
    # args.gn rather than --args: Windows PowerShell 5 drops the quotes from
    # a native command's arguments, and the values need them.
    New-Item -ItemType Directory -Force -Path (Join-Path $Src $Out) | Out-Null
    $Recipe.gn_args | Set-Content -Path (Join-Path (Join-Path $Src $Out) "args.gn") -Encoding ascii
    Invoke-Checked "gn gen" { & .\buildtools\win\gn.exe gen $Out }
    $Ninja = @("-C", $Out)
    if ($Jobs -gt 0) { $Ninja += @("-j", "$Jobs") }
    Invoke-Checked "ninja" { & .\third_party\ninja\ninja.exe @Ninja @($Recipe.targets) }

    # The pack: the files the manifest names, flat, with ANGLE's licence.
    $Stage = Join-Path $WorkDir "stage"
    if (Test-Path $Stage) { Remove-Item -Recurse -Force $Stage }
    New-Item -ItemType Directory -Force -Path $Stage | Out-Null
    foreach ($File in $Recipe.files) {
        $From = Join-Path (Join-Path $Src $Out) $File.built
        if (-not (Test-Path $From)) { throw "the build did not produce $($File.built)" }
        Copy-Item $From (Join-Path $Stage $File.name)
    }
    Copy-Item (Join-Path $Src "LICENSE") (Join-Path $Stage $Recipe.licence_file)
    $Commit = $Recipe.commit
    "Built by scripts\build-angle.ps1 from ANGLE $($Recipe.branch) ($Commit)`nhttps://chromium.googlesource.com/angle/angle/+/$Commit" |
        Set-Content -Path (Join-Path $Stage "BUILD-INFO.txt") -Encoding ascii
} finally {
    Pop-Location
}

$Zip = Join-Path $OutDir "$Name.zip"
if (Test-Path $Zip) { Remove-Item -Force $Zip }
Compress-Archive -Path (Join-Path $Stage "*") -DestinationPath $Zip -CompressionLevel Optimal
Write-Host "zip:    $Zip"
Write-Host "archive_sha256: $((Get-FileHash $Zip -Algorithm SHA256).Hash.ToLower())"
foreach ($Entry in Get-ChildItem $Stage -File) {
    Write-Host "$($Entry.Name): $((Get-FileHash $Entry.FullName -Algorithm SHA256).Hash.ToLower())"
}
