# Builds the renderer to WebAssembly and writes the JS glue into ui/pkg.
param([switch]$Release)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    $profile = if ($Release) { 'release' } else { 'debug' }
    # cargo builds into CARGO_TARGET_DIR when it is set; wasm-bindgen reads from there too
    $targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
    $cargoArgs = @('build', '-p', 'huss-engine', '--lib', '--target', 'wasm32-unknown-unknown')
    if ($Release) { $cargoArgs += '--release' }
    # WebGPU on wasm needs the unstable web-sys APIs.
    $env:RUSTFLAGS = '--cfg=web_sys_unstable_apis'
    cargo @cargoArgs
    if ($LASTEXITCODE) { throw "cargo build failed" }
    wasm-bindgen --target web --no-typescript --out-dir ui/pkg (Join-Path $targetDir "wasm32-unknown-unknown/$profile/huss_engine.wasm")
    if ($LASTEXITCODE) { throw "wasm-bindgen failed" }
    Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
} finally {
    Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
    Pop-Location
}
