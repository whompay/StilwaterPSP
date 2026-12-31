[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$toolchain = 'nightly-2026-09-01'
if (Test-Path -LiteralPath (Join-Path $root '.toolchain/rustup/toolchains')) {
    $env:RUSTUP_HOME = Join-Path $root '.toolchain/rustup'
}
if (Test-Path -LiteralPath (Join-Path $root '.toolchain/cargo/bin/cargo-psp.exe')) {
    $env:CARGO_HOME = Join-Path $root '.toolchain/cargo'
    $env:PATH = (Join-Path $env:CARGO_HOME 'bin') + ";$env:PATH"
}

Push-Location -LiteralPath $root
try {
    cargo "+$toolchain" psp --release --locked
    if ($LASTEXITCODE -ne 0) { throw "PSP build failed ($LASTEXITCODE)" }

    # test builds (scripted route, ignore the pad, save screenshots) never go to the shippable folder
    # psp176: STILWATER_EBOOT_OUT = another folder (relative to the project) for a normal build that must not touch dist
    $folder = if ($env:STILWATER_EBOOT_OUT) { $env:STILWATER_EBOOT_OUT } elseif ($env:STILWATER_QA_BITMAP) { 'dist/StilwaterPSP-QA-NOT-FOR-PSP' } else { 'dist/StilwaterPSP' }
    $game = Join-Path $root $folder
    New-Item -ItemType Directory -Path $game -Force | Out-Null
    Copy-Item -LiteralPath 'target/mipsel-sony-psp/release/stilwater-psp.EBOOT.PBP' -Destination (Join-Path $game 'EBOOT.PBP')
} finally {
    Pop-Location
}
