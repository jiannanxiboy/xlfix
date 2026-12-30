# Package only the archived Slint + read-only WebView2 experiment.
param([string]$Output = "$PSScriptRoot/../../dist/xlfix-startup-demo")
$ErrorActionPreference = 'Stop'
$pack = Join-Path $PSScriptRoot 'out/v021/clients/startup-lab/package.ps1'
if (!(Test-Path -LiteralPath $pack)) { throw 'Run ./build.ps1 first' }
& $pack -Output ([IO.Path]::GetFullPath($Output, $PWD.Path))
