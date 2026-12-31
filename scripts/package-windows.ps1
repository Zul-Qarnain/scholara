# Package Scholara for Windows x86-64 as a portable ZIP.
#
# Usage: powershell -ExecutionPolicy Bypass -File scripts/package-windows.ps1 [output-dir]
#
# Needs: cargo, and pdfium.dll in $env:SCHOLARA_PDFIUM_LIB.
#
# The bundle is self-contained: the desktop app, the daemon it starts as a
# sibling, the CLI and MCP binaries, and the PDF engine DLL. The desktop
# crate looks for `pdfium.dll` next to its executable, so no environment
# variable is needed after unzipping.

param(
    [string]$OutDir = "dist"
)

$ErrorActionPreference = "Stop"

$Root = Resolve-Path (Join-Path $PSScriptRoot "..")
Set-Location $Root

$VersionLine = Select-String -Path "Cargo.toml" -Pattern '^version = "([^"]+)"' | Select-Object -First 1
if (-not $VersionLine) { throw "could not read the workspace version from Cargo.toml" }
$Version = $VersionLine.Matches[0].Groups[1].Value

# The package is named windows-x64, so refuse to build it on ARM64 Windows
# (where cargo would produce arm64 binaries under an x64 name).
if ($env:PROCESSOR_ARCHITECTURE -ne "AMD64") {
    throw "this script builds the x64 package; run it on x64 Windows (PROCESSOR_ARCHITECTURE=$env:PROCESSOR_ARCHITECTURE)"
}

Write-Host "==> Building release binaries for Windows x86-64"
cargo build --release --locked -p scholara-ui -p scholara-cli -p scholara-mcp
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

$PdfiumDir = $env:SCHOLARA_PDFIUM_LIB
if (-not $PdfiumDir) { $PdfiumDir = Join-Path $HOME ".pdfium\lib" }
$Pdfium = Join-Path $PdfiumDir "pdfium.dll"
if (-not (Test-Path $Pdfium)) {
    throw "pdfium.dll not found in $PdfiumDir; set SCHOLARA_PDFIUM_LIB to the directory that holds it"
}

$Name = "Scholara-$Version-windows-x64"
$Pkg = Join-Path $OutDir $Name
if (Test-Path $Pkg) { Remove-Item -Recurse -Force $Pkg }
New-Item -ItemType Directory -Force -Path $Pkg | Out-Null

Write-Host "==> Assembling $Pkg"
Copy-Item "target/release/scholara-desktop.exe",
          "target/release/scholara-d.exe",
          "target/release/scholara.exe",
          "target/release/scholara-mcp.exe" -Destination $Pkg
Copy-Item $Pdfium -Destination $Pkg
foreach ($doc in @("README.md", "LICENSE", "NOTICE", "CHANGELOG.md")) {
    if (Test-Path $doc) { Copy-Item $doc -Destination $Pkg }
}

$Zip = Join-Path $OutDir "$Name.zip"
if (Test-Path $Zip) { Remove-Item -Force $Zip }
Write-Host "==> Building $Zip"
Compress-Archive -Path "$Pkg/*" -DestinationPath $Zip

Write-Host "==> Done"
Get-Item $Zip | Format-Table Name, Length
Write-Host "Unzip it and run scholara-desktop.exe."
