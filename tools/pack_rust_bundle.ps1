# tools/pack_rust_bundle.ps1 - Packs git state, handoff, unslop chart & Rust sources for AI sessions
$ScriptDir = if ($PSScriptRoot) { $PSScriptRoot } else { Split-Path -Parent $MyInvocation.MyCommand.Definition }
$Root = (Split-Path -Parent $ScriptDir).TrimEnd('\', '/')
Set-Location $Root
$out = Join-Path $Root "rust_bundle.txt"
Remove-Item $out -ErrorAction SilentlyContinue

"===== GIT BRANCH & LOG =====" | Out-File $out -Encoding utf8
git branch --show-current | Out-File $out -Append -Encoding utf8
git log --oneline -8 | Out-File $out -Append -Encoding utf8
"===== GIT STATUS =====" | Out-File $out -Append -Encoding utf8
git status --short | Out-File $out -Append -Encoding utf8

if (Get-Command cargo -ErrorAction SilentlyContinue) {
    "===== RUSTC & CARGO CHECK =====" | Out-File $out -Append -Encoding utf8
    rustc --version | Out-File $out -Append -Encoding utf8
    Push-Location (Join-Path $Root "rust")
    cargo check --workspace 2>&1 | Out-File $out -Append -Encoding utf8
    Pop-Location
}

$crateFiles = Get-ChildItem -Recurse (Join-Path $Root "rust\crates") -Include *.toml,*.rs |
              ForEach-Object { $_.FullName.Substring($Root.Length + 1) }
$files = @("HANDOFF_v3_0_RUST.md", ".unslop-anything\chart.md", "rust\Cargo.toml") + $crateFiles

foreach ($f in $files) {
    if (Test-Path $f) {
        "`n===== FILE: $f =====" | Out-File $out -Append -Encoding utf8
        Get-Content $f -Raw -Encoding utf8 | Out-File $out -Append -Encoding utf8
    }
}
Write-Host ("[OK] Packed {0:N1} KB -> {1}" -f ((Get-Item $out).Length / 1KB), $out) -ForegroundColor Green