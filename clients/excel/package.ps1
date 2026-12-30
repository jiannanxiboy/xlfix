# Build and package a local unsigned client. Never include private fixtures or developer logs.
[CmdletBinding()]
param([string]$Output, [switch]$Check)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$client = & "$PSScriptRoot/build.ps1" -PassThru -Check:$Check
if (!$Output) { $Output = "$PSScriptRoot/../../dist/bg-excel-$($client.Page.excel)-win-x64.zip" }
$outputPath = [IO.Path]::GetFullPath($Output, $PWD.Path)
if (Test-Path -LiteralPath $outputPath) { throw "Output already exists: $outputPath" }
# Include dependency metadata and the license/notice texts shipped in the crates.
$metadata = cargo metadata --format-version 1 --locked --manifest-path "$PSScriptRoot/Cargo.toml" --filter-platform x86_64-pc-windows-msvc | ConvertFrom-Json -AsHashtable
if ($LASTEXITCODE -or !$metadata) { throw 'Cannot read locked dependency metadata' }
$notices = [Text.StringBuilder]::new()
[void]$notices.AppendLine("xlfix Excel client · Windows x64 · Rust dependencies (including build tools)")
foreach ($pkg in $metadata.packages) {
    if (!$pkg.source) { continue }
    [void]$notices.AppendLine("`n=== $($pkg.name) $($pkg.version) · $($pkg.license) ===")
    $dir = [IO.Path]::GetDirectoryName($pkg.manifest_path)
    $texts = @(Get-ChildItem -LiteralPath $dir -File | Where-Object Name -Match '^(LICENSE|LICENCE|NOTICE|COPYING)([.-].*)?$')
    foreach ($text in $texts) {
        [void]$notices.AppendLine($text.Name)
        [void]$notices.AppendLine([IO.File]::ReadAllText($text.FullName))
    }
}
$files = @($client.Dll, $client.Exe, "$PSScriptRoot/addin.ps1", "$PSScriptRoot/README.md",
           "$($client.OutDir)/desktop.json", "$($client.OutDir)/WEB-NOTICES.txt")
$null = [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($outputPath))
$staged = "$outputPath.$([guid]::NewGuid()).tmp"
try {
    $zip = [IO.Compression.ZipFile]::Open($staged, [IO.Compression.ZipArchiveMode]::Create)
    try {
        $hashes = foreach ($file in $files) {
            $name = [IO.Path]::GetFileName($file)
            $null = [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $file, $name)
            "$((Get-FileHash -LiteralPath $file).Hash)  $name"
        }
        foreach ($item in @{
            'THIRD-PARTY-NOTICES.txt' = $notices.ToString()
            'SHA256.txt' = $hashes -join [Environment]::NewLine
        }.GetEnumerator()) {
            $writer = [IO.StreamWriter]::new($zip.CreateEntry($item.Key).Open())
            try { $writer.WriteLine($item.Value) } finally { $writer.Dispose() }
        }
    } finally { $zip.Dispose() }
    [IO.File]::Move($staged, $outputPath)
} finally {
    if (Test-Path -LiteralPath $staged) { Remove-Item -LiteralPath $staged }
}
Get-FileHash -LiteralPath $outputPath
