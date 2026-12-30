# Replay the pre-port benchmark from a clean, pinned source tree. A production
# WebView2 build must never be measured or packaged under the name "Slint".
param([switch]$PrepareOnly)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$revision = '1195a3c718ee1c3649a998d102ee79817e964423'
$base = Join-Path $PSScriptRoot 'out/v021'
$marker = Join-Path $base 'revision.txt'
if (!(Test-Path -LiteralPath $base)) {
    $null = [IO.Directory]::CreateDirectory((Split-Path -Parent $base))
    $archive = Join-Path $PSScriptRoot "out/lab-$([guid]::NewGuid()).zip"
    try {
        git -C "$PSScriptRoot/../.." archive --format=zip "--output=$archive" $revision -- Cargo.toml Cargo.lock src crates packages/sdk clients/web clients/excel clients/startup-lab
        [IO.Compression.ZipFile]::ExtractToDirectory($archive, $base)
        [IO.File]::WriteAllText($marker, $revision)
    } finally {
        if (Test-Path -LiteralPath $archive) { Remove-Item -LiteralPath $archive }
    }
}
if (!(Test-Path -LiteralPath $marker) -or [IO.File]::ReadAllText($marker) -ne $revision) {
    throw "Unrecognized lab source in $base. Use a fresh checkout."
}
if (!$PrepareOnly) {
    & "$base/clients/startup-lab/build.ps1"
}
