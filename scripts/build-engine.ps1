# Builds the renderer to WebAssembly and writes the JS glue into ui/pkg.
param([switch]$Release)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    $profile = if ($Release) { 'release' } else { 'debug' }
    $cargoArgs = @('build', '-p', 'huss-engine', '--lib', '--target', 'wasm32-unknown-unknown')
    if ($Release) { $cargoArgs += '--release' }
    # WebGPU on wasm needs the unstable web-sys APIs.
    $env:RUSTFLAGS = '--cfg=web_sys_unstable_apis'
    cargo @cargoArgs
    if ($LASTEXITCODE) { throw "cargo build failed" }
    wasm-bindgen --target web --no-typescript --out-dir ui/pkg "target/wasm32-unknown-unknown/$profile/huss_engine.wasm"
    if ($LASTEXITCODE) { throw "wasm-bindgen failed" }
} finally {
    Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
    Pop-Location
}
