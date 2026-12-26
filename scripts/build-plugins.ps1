# Builds every WinRust plugin (MIT OR Apache-2.0; incl. rs-desktop, never embedding Arke AGPL-3.0-only)
# and copies the 14 exes listed in payload.txt into payload\. No admin needed.
#   powershell -ExecutionPolicy Bypass -File scripts\build-plugins.ps1
# cargo only rebuilds what changed, so this is also the fast path after editing one plugin.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
function Build([string]$dir, [string[]]$a) {
    Push-Location $dir
    try { cargo build --release @a; if ($LASTEXITCODE) { throw "cargo build failed in $dir" } } finally { Pop-Location }
}
Build $root '--workspace', '--exclude', 'plugin-launcher' # the launcher embeds payload\, so it is built after the copy
Build "$root\plugins\rust-search" @()                     # outside the workspace (needs panic = unwind, see Cargo.toml)
Build "$root\plugins\macdock" @()                         # outside the workspace (needs panic = unwind & windows 0.58)
New-Item -ItemType Directory -Force "$root\payload" | Out-Null
foreach ($l in Get-Content "$root\payload.txt") {
    if ($l -match '^\s*(#|$)') { continue }
    $name, $src = $l -split '=', 2
    Copy-Item (Join-Path $root $src.Trim()) (Join-Path "$root\payload" $name.Trim()) -Force
}

# Companion CPU/hardware sensor provider (MPL-2.0 LibreHardwareMonitor v0.9.6 + signed PawnIO 2.2.0)
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
$companions = @(
    @{
        Name   = 'LibreHardwareMonitor.zip'
        Url    = 'https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/releases/download/v0.9.6/LibreHardwareMonitor.zip'
        Sha256 = '086d9f1b5a99e643edc2cfaaac16051685b551e4c5ac0b32a57c58c0e529c001'
    },
    @{
        Name   = 'PawnIO_setup.exe'
        Url    = 'https://github.com/namazso/PawnIO.Setup/releases/download/2.2.0/PawnIO_setup.exe'
        Sha256 = '1f519a22e47187f70a1379a48ca604981c4fcf694f4e65b734aaa74a9fba3032'
    }
)
foreach ($c in $companions) {
    $dst = Join-Path "$root\payload" $c.Name
    $need = $true
    if (Test-Path $dst) {
        $cur = (Get-FileHash $dst -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($cur -eq $c.Sha256) { $need = $false }
    }
    if ($need) {
        Write-Host "downloading $($c.Name)..."
        Invoke-WebRequest -Uri $c.Url -OutFile $dst -UseBasicParsing
        $got = (Get-FileHash $dst -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($got -ne $c.Sha256) {
            Remove-Item $dst -Force -ErrorAction SilentlyContinue
            throw "$($c.Name) SHA-256 mismatch: expected $($c.Sha256), got $got"
        }
    }
}
Write-Host "payload\ refreshed"
