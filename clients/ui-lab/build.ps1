# Build one executable at a time. The three renderers are mutually exclusive.
param([switch]$Test, [switch]$TimeRelink, [switch]$InventoryOnly)
$ErrorActionPreference = "Stop"
Push-Location $PSScriptRoot
try {
    New-Item -ItemType Directory -Force -Path target,results | Out-Null
    $data = foreach ($kind in 'win32','femto','skia','gp') {
        $features = if ($kind -eq 'win32') { @() } else { @('--features',$kind) }
        $exe = "target/xlfix-$kind.exe"
        if (!$InventoryOnly) {
            cargo build --release --locked -j 10 @features
            if ($LASTEXITCODE) { throw "Build failed for $kind" }
            Copy-Item -LiteralPath target/release/xlfix-ui-lab.exe -Destination $exe
        }
        $tree = cargo tree --locked -e normal,build --prefix none --format '{p}' @features
        if ($LASTEXITCODE) { throw "cargo tree failed for $kind" }
        $packages = $tree | ForEach-Object {
            if ($_ -match '^(\S+ v\S+)') { $Matches[1] }
        } | Sort-Object -Unique
        $seconds = $null
        if ($TimeRelink) {
            # Force a new compile of the UI binary only. Dependencies are already built.
            $cfg = "lab_edit_" + [guid]::NewGuid().ToString('N')
            $timer = [Diagnostics.Stopwatch]::StartNew()
            cargo rustc --release --locked -j 10 --bin xlfix-ui-lab @features -- --cfg $cfg
            if ($LASTEXITCODE) { throw "Rebuild failed for $kind" }
            $seconds = [math]::Round($timer.Elapsed.TotalSeconds,3)
        }
        if ($Test) {
            cargo test --locked --release -j 10 @features
            if ($LASTEXITCODE) { throw "Tests failed for $kind" }
        }
        [pscustomobject]@{
            kind = $kind
            deps = $packages.Count - 1
            exe_bytes = (Get-Item -LiteralPath $exe).Length
            sha256 = (Get-FileHash -LiteralPath $exe).Hash
            relink_s = $seconds
        }
    }
    $data | Where-Object { $_.kind } | Export-Csv "results/build.csv" -NoTypeInformation -Encoding utf8
} finally {
    Pop-Location
}
