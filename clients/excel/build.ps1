# Build both release targets and return their exact artifact paths to the packager.
[CmdletBinding()]
param([switch]$Check, [switch]$PassThru)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
if (!$IsWindows -or [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -ne 'X64') {
    throw 'Use PowerShell 7 x64 on Windows'
}
$python = $env:XLFIX_PYTHON ?? 'py'
Push-Location $PSScriptRoot
try {
    if (!(Test-Path -LiteralPath '../web/node_modules')) {
        npm ci --prefix ../web --ignore-scripts --no-audit --no-fund | Out-Host
    }
    npm run check --prefix ../web | Out-Host
    if ($Check) {
        cargo fmt --all -- --check | Out-Host
        cargo clippy --locked --workspace --all-targets -- -D warnings | Out-Host
        cargo test --locked --workspace | Out-Host
        & $python -B desktop/test_page.py | Out-Host
    }
    $out = $dll = $exe = $null
    cargo build --release --workspace --locked --message-format=json-render-diagnostics | ForEach-Object {
        $event = $_ | ConvertFrom-Json -AsHashtable
        if ($event.reason -eq 'compiler-artifact' -and $event.target.name -eq 'xlfix_desktop') {
            $exe = $event.executable
        } elseif ($event.reason -eq 'compiler-artifact' -and $event.target.name -eq 'xlfix_excel') {
            $dll = $event.filenames | Where-Object { $_.EndsWith('xlfix_excel.dll') }
        } elseif ($event.reason -eq 'build-script-executed' -and
                  (Test-Path -LiteralPath "$($event.out_dir)/desktop.json" -PathType Leaf)) {
            $out = $event.out_dir
        }
    }
    if (!$out -or !$exe -or !$dll) { throw 'Missing desktop UI, client executable or add-in DLL' }
    $page = Get-Content -LiteralPath "$out/desktop.json" -Raw | ConvertFrom-Json -AsHashtable
    if (!$page.excel -or $page.wasm_sha256 -or $page.sha256 -ne (Get-FileHash -LiteralPath "$out/desktop.html").Hash) {
        throw 'Unexpected desktop bundle'
    }
    $artifacts = [pscustomobject]@{Exe=$exe; Dll=$dll; OutDir=$out; Page=$page}
    if ($PassThru) { $artifacts }
    else {
        "bg Excel $($page.excel) / Web $($page.version) / $($page.build)"
        Get-FileHash -LiteralPath $dll,$exe
    }
} finally { Pop-Location }
