# Standalone Windows build. Do not load the Linux desktop's Cargo wrapper.
$ErrorActionPreference = "Stop"
$manifest = Join-Path $PSScriptRoot "..\rust\viewer\Cargo.toml"
$process = Get-Process -Id $PID
$mask = $process.ProcessorAffinity.ToInt64()
$cpu = $mask -band (-$mask)
Push-Location -LiteralPath ([System.IO.Path]::GetTempPath())
try {
    $process.ProcessorAffinity = [IntPtr]$cpu
    cargo build --locked --release --jobs 1 --manifest-path $manifest
    if ($LASTEXITCODE -ne 0) { throw "Viewer build failed" }
} finally {
    $process.ProcessorAffinity = [IntPtr]$mask
    Pop-Location
}
