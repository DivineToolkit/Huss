# Builds the renderer to WebAssembly and writes the JS glue into ui/pkg, and builds the ZZZ replay helper.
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
    Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
    # The ZZZ replay helper (a separate exe XXMI loads into), shipped beside huss.exe.
    $helperArgs = @('build', '-p', 'huss-replay')
    if ($Release) { $helperArgs += '--release' }
    cargo @helperArgs
    if ($LASTEXITCODE) { throw "cargo build huss-replay failed" }
    $targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
    New-Item -ItemType Directory -Force (Join-Path $root 'src-tauri/binaries') | Out-Null
    Copy-Item (Join-Path $targetDir "$profile/huss-replay.exe") (Join-Path $root 'src-tauri/binaries/huss-replay.exe') -Force
} finally {
    Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
    Pop-Location
}
