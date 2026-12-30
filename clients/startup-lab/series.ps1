# Dedicated 96-DPI interactive desktop. During flow/quick the picker opens
# the local trusted workbook1.xlsx. The benchmark never generates a copy.
param(
    [string]$Output = "$PSScriptRoot/out/series",
    [ValidateSet("home","fresh","idle","quick","flow","saved","reopen","display")]
    [string[]]$Cases = @("home","fresh","idle","quick","flow","saved","reopen","display")
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$folder = [IO.Path]::GetFullPath($Output, $PWD.Path)
$null = [IO.Directory]::CreateDirectory($folder)
Push-Location $PSScriptRoot
try {
    $build = Get-FileHash -LiteralPath 'out/v021/clients/excel/target/release/xlfix_desktop.exe','out/v021/clients/startup-lab/target/release/xlfix-startup.exe','out/v021/clients/startup-lab/out/app.html' |
        Select-Object @{n='File';e={Split-Path $_.Path -Leaf}},Hash
    if (Test-Path -LiteralPath "$folder/build.csv") {
        if (Compare-Object (Import-Csv "$folder/build.csv") $build -Property File,Hash) { throw "Binaries changed. Use a new output directory." }
    } else {
        $build | Export-Csv -NoTypeInformation -Path "$folder/build.csv"
    }
    foreach ($case in $Cases) {
        $dest = Join-Path $folder "$case.csv"
        if (Test-Path -LiteralPath $dest) { throw "Output already exists: $dest" }
        switch ($case) {
            home   { py -B measure.py $dest --case home --kinds slint web web-sw fast fast-sw defer --warm 1 --rounds 30 }
            fresh  { py -B measure.py $dest --case fresh --kinds slint web web-sw --rounds 10 }
            idle   { py -B measure.py $dest --case idle --kinds slint web web-sw defer --rounds 5 }
            quick  { py -B measure.py $dest --case quick --rounds 7 }
            flow   { py -B measure.py $dest --case flow --rounds 7 }
            saved  { py -B measure.py $dest --case saved --kinds slint web web-sw --rounds 10 }
            reopen { py -B measure.py $dest --case reopen --kinds slint web web-sw --rounds 5 }
            display { py -B measure.py $dest --case display --kinds slint web --rounds 10 }
        }
    }
} finally {
    Pop-Location
}
