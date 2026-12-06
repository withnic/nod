$ErrorActionPreference = 'Stop'

try {
    Set-Location -LiteralPath $PSScriptRoot
    $env:CARGO_TARGET_DIR = Join-Path $PSScriptRoot 'target'
    $rustTarget = 'x86_64-pc-windows-msvc'
    $releaseDir = Join-Path $env:CARGO_TARGET_DIR "$rustTarget/release"
    $cliVersion = '2.11.4'
    $toolsDir = Join-Path $env:CARGO_TARGET_DIR "windows-tools/$cliVersion"
    $cli = Join-Path $toolsDir 'cargo-tauri.exe'

    $cargo = Get-Command cargo -ErrorAction Stop
    $cargoDir = Split-Path -Parent $cargo.Source
    $pathEntries = @($cargoDir) + @(
        ($env:PATH -split ';') |
            ForEach-Object { $_.Trim().Trim('"') } |
            Where-Object { $_ -and $_ -ne $cargoDir }
    )
    $env:PATH = $pathEntries -join ';'
    if (-not (Test-Path -LiteralPath $cli -PathType Leaf)) {
        Write-Host "Downloading Tauri CLI $cliVersion..."
        New-Item -ItemType Directory -Path $toolsDir -Force | Out-Null
        $archive = Join-Path $toolsDir 'cargo-tauri.zip'
        $url = "https://github.com/tauri-apps/tauri/releases/download/tauri-cli-v$cliVersion/cargo-tauri-$rustTarget.zip"
        try {
            Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $archive
        } catch {
            # Some Windows environments restrict PowerShell's TLS provider.
            if (-not (Get-Command node -ErrorAction SilentlyContinue)) {
                throw
            }
            $download = @'
fetch(process.argv[2]).then(async (response) => {
    if (!response.ok) throw new Error(`Download failed: HTTP ${response.status}`);
    require('node:fs').writeFileSync(process.argv[3], Buffer.from(await response.arrayBuffer()));
}).catch((error) => {
    console.error(error);
    process.exitCode = 1;
});
'@
            $download | & node - $url $archive
            if ($LASTEXITCODE -ne 0) {
                throw 'Could not download the Tauri CLI.'
            }
        }
        $expectedHash = '0743e30a661a35d63339b24cf63828f97ba5389a1d7f13b368a542794dd0a3f3'
        $sha256 = [System.Security.Cryptography.SHA256]::Create()
        try {
            $hash = [BitConverter]::ToString($sha256.ComputeHash([IO.File]::ReadAllBytes($archive))).Replace('-', '')
        } finally {
            $sha256.Dispose()
        }
        if ($hash -ne $expectedHash) {
            throw 'Tauri CLI archive checksum mismatch.'
        }
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        $zip = [IO.Compression.ZipFile]::OpenRead($archive)
        $pendingCli = "$cli.download"
        try {
            [IO.Compression.ZipFileExtensions]::ExtractToFile($zip.GetEntry('cargo-tauri.exe'), $pendingCli, $true)
        } finally {
            $zip.Dispose()
        }
        Move-Item -LiteralPath $pendingCli -Destination $cli -Force
        Remove-Item -LiteralPath $archive
    }

    & $cli tauri build --ci --target $rustTarget --bundles nsis -- --locked
    if ($LASTEXITCODE -ne 0) {
        throw "Tauri build failed with exit code $LASTEXITCODE."
    }

    Write-Host ""
    Write-Host "Standalone app: $releaseDir\nod.exe"
    Write-Host "Installer:      $releaseDir\bundle\nsis\*-setup.exe"
    exit 0
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}
