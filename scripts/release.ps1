# Publishes a GitHub release with a fresh WinRust.exe.
#   release.ps1 v0.2.0 [-Notes "text"] [-ArkeBundleDir "path\to\arke-companion"]
# Rebuilds everything (build-all.ps1), pushes pending changes, tags, uploads the exe.
# Arke (AGPL-3.0-only, mere aggregate) is NEVER embedded into WinRust.exe or Git; pass -ArkeBundleDir only when
# verifying an optional offline companion bundle containing arke-0.13.2.exe + .minisig + SOURCE_OFFER.txt (LIC-07/LIC-08).
param([Parameter(Mandatory)][string]$Version, [string]$Notes, [string]$ArkeBundleDir)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
Set-Location $root
if ($Version -notmatch '^v\d+\.\d+\.\d+$') { throw 'version must look like v0.2.0' }
# the installer shows its own version (CARGO_PKG_VERSION)
$toml = Get-Content "$root\Cargo.toml" -Raw
$toml = [regex]::Replace($toml, '(?m)^version = "[^"]*"', "version = `"$($Version.TrimStart('v'))`"", 1)
[IO.File]::WriteAllText("$root\Cargo.toml", $toml)
& "$PSScriptRoot\build-all.ps1"
$dir = Join-Path $env:TEMP "winrust-release-$Version"
if (Test-Path $dir) { Remove-Item $dir -Recurse -Force }
New-Item -ItemType Directory $dir | Out-Null
$exe = Join-Path $dir 'WinRust.exe'
Copy-Item "$root\target\release\plugin-launcher.exe" $exe -Force
if ($ArkeBundleDir) {
    $req = @('arke-0.13.2.exe', 'arke-0.13.2.exe.minisig', 'LICENSE', 'NOTICE', 'THIRD_PARTY_NOTICES.md', 'THIRD_PARTY_LICENSES.md', 'SOURCE_OFFER.txt')
    foreach ($f in $req) {
        if (-not (Test-Path (Join-Path $ArkeBundleDir $f))) { throw "Arke companion bundle missing $f (LIC-07/LIC-08)" }
    }
    Write-Host "Arke companion bundle verified at $ArkeBundleDir (kept separate as mere aggregate; never embedded in WinRust.exe)"
}
$assets = @(Get-ChildItem $dir | ForEach-Object FullName)
& "$PSScriptRoot\publish.ps1" -Message "Release $Version"
git tag $Version
git push origin $Version
if ($Notes) {
    # through a file: Windows PowerShell mangles double quotes inside a multi-line argument to a native exe
    $nf = Join-Path $env:TEMP "winrust-notes-$Version.md"
    [IO.File]::WriteAllText($nf, $Notes, (New-Object Text.UTF8Encoding $false))
    gh release create $Version @assets --repo vxxuz/WinRust --title "WinRust $Version" --notes-file $nf
    Remove-Item $nf
}
else { gh release create $Version @assets --repo vxxuz/WinRust --title "WinRust $Version" --generate-notes }
if ($LASTEXITCODE) { throw "gh release create failed (the tag $Version is already pushed: rerun only this step)" }
