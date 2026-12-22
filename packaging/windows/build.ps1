<#
.SYNOPSIS
  Builds what a Windows release ships: an installer, a portable zip and their checksums.

.DESCRIPTION
  Needs Rust, and WiX 5 as `wix` (dotnet tool install --global wix --version 5.0.2).
  cargo-about writes the third-party notices; without it the script stops, because the
  licences of the libraries ask for them.

  Signing: set WINGMODE_SIGN to a command that signs the file it gets as its last argument,
  such as "signtool sign /fd sha256 /tr http://timestamp.digicert.com /td sha256 /a".
  Without it the files are not signed, and Windows warns when they are first opened.

.EXAMPLE
  pwsh packaging/windows/build.ps1
#>
param(
    [string]$Target = 'x86_64-pc-windows-msvc',
    [string]$Out = 'dist',
    # Package what is in the target folder already.
    [switch]$SkipBuild
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

$root = (Resolve-Path "$PSScriptRoot/../..").Path
Push-Location $root
try {
    $version = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).packages |
        Where-Object name -EQ 'wingmode-app' | Select-Object -ExpandProperty version
    $arch = if ($Target.StartsWith('aarch64')) { 'arm64' } else { 'x64' }
    $name = "wingmode-$version-windows-$arch"
    New-Item -ItemType Directory -Force $Out | Out-Null
    $Out = (Resolve-Path $Out).Path

    if (-not $SkipBuild) {
        # Two builds: together, the app's speech library would end up in the command line too.
        cargo build --release --locked --target $Target -p wingmode-cli --no-default-features
        cargo build --release --locked --target $Target -p wingmode-app
    }
    $bin = "$root/target/$Target/release"
    if ($SkipBuild -and -not (Test-Path "$bin/wingmode.exe")) { $bin = "$root/target/release" }
    $exes = "$bin/wingmode.exe", "$bin/wingmode-app.exe"

    # A fresh Windows has no Visual C++ runtime, so a program that asks for it does not start there.
    # RUSTFLAGS in the environment would switch off the setting in .cargo/config.toml.
    foreach ($exe in $exes) {
        $text = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($exe))
        if ($text -match '(?i)(vcruntime|msvcp)\d+(_\d)?\.dll') { throw "$exe needs $($Matches[0])" }
    }

    function Invoke-Sign([string[]]$Files) {
        if (-not $env:WINGMODE_SIGN) { return }
        $program, $rest = $env:WINGMODE_SIGN -split ' '
        foreach ($f in $Files) { & $program @rest $f }
    }
    Invoke-Sign $exes

    $notices = "$Out/THIRD_PARTY_NOTICES.html"
    cargo about generate --config packaging/about.toml packaging/about.hbs --output-file $notices

    # Portable: unpack anywhere and run.
    $folder = "$Out/$name"
    Remove-Item -Recurse -Force $folder -ErrorAction Ignore
    New-Item -ItemType Directory $folder | Out-Null
    Copy-Item $exes $folder
    Copy-Item LICENSE-MIT, LICENSE-APACHE, README.md, $notices $folder
    Compress-Archive -Force -Path $folder -DestinationPath "$Out/$name.zip"
    Remove-Item -Recurse -Force $folder

    wix build packaging/windows/wingmode.wxs -arch $arch `
        -d "Version=$version" -d "Bin=$bin" -d "Root=$root" -d "Notices=$notices" `
        -pdbtype none -o "$Out/$name.msi"
    Invoke-Sign "$Out/$name.msi"

    $sums = Get-ChildItem "$Out/*.msi", "$Out/*.zip" | Sort-Object Name | ForEach-Object {
        "$((Get-FileHash $_ -Algorithm SHA256).Hash.ToLower())  $($_.Name)"
    }
    # The format of sha256sum: line feeds, no byte order mark.
    [IO.File]::WriteAllText("$Out/SHA256SUMS", ($sums -join "`n") + "`n")
    Get-ChildItem $Out | Format-Table Name, @{ n = 'MB'; e = { [math]::Round($_.Length / 1MB, 1) } }
}
finally {
    Pop-Location
}
