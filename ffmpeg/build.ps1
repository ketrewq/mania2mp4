# Builds ffmpeg.exe with Docker into ..\..\dist\ffmpeg, next to the sources it was made from.
$ErrorActionPreference = 'Stop'
$x264 = 'b35605ace3ddf7c1a5d67a2eb553f034aef41d55'
$output = "$PSScriptRoot\..\..\dist\ffmpeg"
$sources = "$PSScriptRoot\src"
New-Item -ItemType Directory -Force $sources, $output | Out-Null
$urls = @(
    'https://ffmpeg.org/releases/ffmpeg-8.1.4.tar.xz',
    "https://code.videolan.org/videolan/x264/-/archive/$x264/x264-$x264.tar.bz2"
)
foreach ($url in $urls) {
    $file = Join-Path $sources (Split-Path $url -Leaf)
    if (-not (Test-Path $file)) { curl.exe -fsSL -o $file $url; if ($LASTEXITCODE) { throw "download failed: $url" } }
}
docker build --output "type=local,dest=$output" $PSScriptRoot
if ($LASTEXITCODE) { throw 'ffmpeg build failed' }

# GPL: whoever gets ffmpeg.exe must be able to get its exact source and build script.
& "$env:SystemRoot\System32\tar.exe" -cf "$output\ffmpeg-source.tar" -C $PSScriptRoot src Dockerfile SHA256SUMS build.ps1
if ($LASTEXITCODE) { throw 'source archive failed' }
Write-Output "ready: $((Resolve-Path $output).Path)"
