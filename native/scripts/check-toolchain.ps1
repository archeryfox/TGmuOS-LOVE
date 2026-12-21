$ErrorActionPreference = "Stop"

Write-Host "== Rust toolchain =="
if (-not (Get-Command rustc -ErrorAction SilentlyContinue)) {
    throw "rustc not found. Install Rust with rustup: https://rustup.rs/"
}
rustc --version
cargo --version

Write-Host "`n== Installed targets =="
rustup target list --installed

Write-Host "`n== Host smoke check =="
Push-Location (Join-Path $PSScriptRoot "..")
try {
    cargo check
} finally {
    Pop-Location
}
