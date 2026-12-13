# Build from a regular stable MSVC installation, or an installed GNU toolchain with MinGW binutils.
param([switch]$Gnu,[switch]$Verify)
$ErrorActionPreference='Stop'
Set-Location (Join-Path $PSScriptRoot '..')
$env:Path="$HOME\.cargo\bin;$env:Path"
if($Gnu){
    $env:RUSTUP_TOOLCHAIN='stable-x86_64-pc-windows-gnu'
    if((rustc --version) -notmatch '^rustc 1\.100\.0 '){throw 'Use Rust 1.100.0 or the pinned default toolchain'}
    $local=Join-Path (Get-Location) 'target\gnu\mingw64\bin'
    if(Test-Path -LiteralPath "$local\dlltool.exe"){$env:Path="$local;$env:Path"}
    if(!(Get-Command dlltool.exe -ErrorAction SilentlyContinue)){throw 'Add MinGW-w64 binutils to PATH'}
}
cargo build --workspace --release --locked
if($LASTEXITCODE){throw 'Build failed'}
if($Verify){
    cargo fmt --all --check
    if($LASTEXITCODE){throw 'Formatting check failed'}
    cargo clippy --locked --workspace --all-targets --release -- -D warnings
    if($LASTEXITCODE){throw 'Clippy failed'}
    cargo test --workspace --release --locked
    if($LASTEXITCODE){throw 'Tests failed'}
}
