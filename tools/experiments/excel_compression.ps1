# Run from the repo root on trusted, local XLSX fixtures only.
param(
    [Parameter(Mandatory)][string]$Source,
    [Parameter(Mandatory)][string]$Destination,
    [int]$Rounds = 2
)
$ErrorActionPreference = "Stop"
if ($Rounds -lt 1) { throw "Rounds must be positive" }
$inputs = @(Get-ChildItem -LiteralPath $Source -Filter '*.xlsx' -File |
    Where-Object { !$_.Name.StartsWith('~$') } | Sort-Object Length)
if (!$inputs.Count) { throw "No inputs" }
$root = New-Item -ItemType Directory -Path $Destination
$app = New-Object -ComObject Excel.Application
if ($app.Workbooks.Count) { throw "Expected a private Excel instance" }
try {
    $app.AutomationSecurity = 3
    $app.EnableEvents = $false
    $app.DisplayAlerts = $false
    "Excel $($app.Version) build $($app.Build)"
    for ($round = 1; $round -le $Rounds; $round++) {
        $dir = New-Item -ItemType Directory -Path (Join-Path $root.FullName "$round")
        foreach ($file in $inputs) {
            $out = Join-Path $dir.FullName $file.Name
            if (Test-Path -LiteralPath $out) { throw "Output exists" }
            $book = $app.Workbooks.Open($file.FullName, 0, $true)
            try {
                if ($book.RepairMode) { throw "Excel recovery on $($file.Name)" }
                $book.SaveCopyAs($out)
                "$round $($file.Name) $($file.Length) -> $((Get-Item -LiteralPath $out).Length)"
            } finally {
                $book.Close($false)
            }
        }
        $inputs = Get-ChildItem -LiteralPath $dir.FullName -File -Filter '*.xlsx'
    }
} finally {
    $app.Quit()
}
