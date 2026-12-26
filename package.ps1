# Builds the Windows app and packs the files of a GitHub release.
#   .\ffmpeg\build.ps1    once (needs Docker): ffmpeg.exe and its source archive
#   .\package.ps1         app -> ..\dist\mania2mp4, release files -> ..\dist\release
param(
    [string]$Output = "$PSScriptRoot\..\dist\mania2mp4",
    [string]$Release = "$PSScriptRoot\..\dist\release"
)
$ErrorActionPreference = 'Stop'

$ffmpeg = "$PSScriptRoot\..\dist\ffmpeg"
foreach ($file in 'ffmpeg.exe', 'LICENSE-ffmpeg-GPLv2.txt', 'ffmpeg-source.tar') {
    if (-not (Test-Path "$ffmpeg\$file")) { throw "$file is missing: run .\ffmpeg\build.ps1 first" }
}
# OneDrive locks files while syncing, so build outside of it.
if (-not $env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = 'C:\m2m-target' }

Push-Location "$PSScriptRoot\frontend"
try {
    if (-not (Test-Path node_modules)) { npm.cmd ci; if ($LASTEXITCODE) { throw 'npm ci failed' } }
    npm.cmd run build
    if ($LASTEXITCODE) { throw 'UI build failed' }
} finally { Pop-Location }

$licenses = [System.Text.StringBuilder]::new()
[void]$licenses.AppendLine('mania2mp4.exe contains the following open source packages.')
Push-Location "$PSScriptRoot\backend"
try {
    cargo build --release --locked --bin mania2mp4
    if ($LASTEXITCODE) { throw 'app build failed' }
    [Console]::OutputEncoding = [System.Text.Encoding]::UTF8
    $metadata = cargo metadata --format-version 1 --locked --filter-platform x86_64-pc-windows-msvc | ConvertFrom-Json
    if ($LASTEXITCODE) { throw 'cargo metadata failed' }
} finally { Pop-Location }
[void]$licenses.AppendLine("`n==== svelte (MIT) https://github.com/sveltejs/svelte")
[void]$licenses.AppendLine([IO.File]::ReadAllText("$PSScriptRoot\frontend\node_modules\svelte\LICENSE.md"))
foreach ($package in $metadata.packages | Where-Object source | Sort-Object name) {
    [void]$licenses.AppendLine("`n==== $($package.name) $($package.version) ($($package.license)) $($package.repository)")
    Get-ChildItem (Split-Path $package.manifest_path) -File |
        Where-Object Name -Match '^(LICEN[SC]E|COPYING|NOTICE|UNLICENSE)' |
        ForEach-Object { [void]$licenses.AppendLine([IO.File]::ReadAllText($_.FullName)) }
}

New-Item -ItemType Directory -Force $Output, $Release | Out-Null
Copy-Item "$env:CARGO_TARGET_DIR\release\mania2mp4.exe", "$ffmpeg\ffmpeg.exe", "$ffmpeg\LICENSE-ffmpeg-GPLv2.txt", "$PSScriptRoot\ffmpeg\README-ffmpeg.txt" $Output -Force
[IO.File]::WriteAllText("$((Resolve-Path $Output).Path)\THIRD-PARTY-LICENSES.txt", $licenses.ToString())
if (Test-Path "$PSScriptRoot\LICENSE") { Copy-Item "$PSScriptRoot\LICENSE" "$Output\LICENSE.txt" -Force }

# The names stay the same in every version, so releases/latest/download/<name> always works.
# Windows PowerShell's Compress-Archive writes backslash paths, which some unzip programs reject.
$folder = (Resolve-Path $Output).Path
& "$env:SystemRoot\System32\tar.exe" -a -cf "$Release\mania2mp4-windows.zip" -C (Split-Path $folder) (Split-Path $folder -Leaf)
if ($LASTEXITCODE) { throw "zip failed" }
Copy-Item "$ffmpeg\ffmpeg-source.tar" $Release -Force
Get-ChildItem $Release | Format-Table Name, Length
