<#
Bump the app version, or tag a release.

  pwsh ./release.ps1 bump patch   # 0.2.0 -> 0.2.1 (bug fixes)
  pwsh ./release.ps1 bump minor   # 0.2.0 -> 0.3.0 (new features)
  pwsh ./release.ps1 bump major   # 0.2.0 -> 1.0.0
  pwsh ./release.ps1 tag          # on main after the bump is merged: push v<version>

bump runs on a branch (main takes changes only through pull requests). It
updates src-tauri/tauri.conf.json, the workspace Cargo.toml and Cargo.lock,
and commits them. tag creates v<version> on the latest main and pushes it,
which starts the Release workflow.
#>
param(
    [Parameter(Mandatory = $true, Position = 0)]
    [ValidateSet('bump', 'tag')]
    [string]$Command,

    [Parameter(Position = 1)]
    [ValidateSet('patch', 'minor', 'major')]
    [string]$Part
)

$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot

$configPath = 'src-tauri/tauri.conf.json'
$cargoPath = 'Cargo.toml'
$configPattern = '(?m)^  "version": "(\d+\.\d+\.\d+)",'
$cargoPattern = '(?m)^version = "(\d+\.\d+\.\d+)"'
$utf8 = New-Object System.Text.UTF8Encoding($false)

function Invoke-Checked([string]$File, [string[]]$Arguments) {
    & $File @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "$File $($Arguments -join ' ') failed (exit $LASTEXITCODE)"
    }
}

function Get-GitOutput([string[]]$Arguments) {
    $output = & git @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "git $($Arguments -join ' ') failed (exit $LASTEXITCODE)"
    }
    return $output
}

function Read-Text([string]$Path) {
    return [IO.File]::ReadAllText((Join-Path $PSScriptRoot $Path), $utf8)
}

function Write-Text([string]$Path, [string]$Text) {
    [IO.File]::WriteAllText((Join-Path $PSScriptRoot $Path), $Text, $utf8)
}

function Get-FileVersion([string]$Path, [string]$Pattern) {
    $found = [regex]::Matches((Read-Text $Path), $Pattern)
    if ($found.Count -ne 1) {
        throw "Expected one version line in $Path, found $($found.Count)"
    }
    return $found[0].Groups[1].Value
}

function Get-CurrentVersion {
    $config = Get-FileVersion $configPath $configPattern
    $cargo = Get-FileVersion $cargoPath $cargoPattern
    if ($config -ne $cargo) {
        throw "Versions differ: $configPath has $config, $cargoPath has $cargo"
    }
    return $config
}

function Get-LatestTag {
    $latest = $null
    foreach ($tag in (Get-GitOutput @('tag', '--list', 'v*'))) {
        if ($tag -match '^v(\d+\.\d+\.\d+)$') {
            $version = [version]$Matches[1]
            if ($null -eq $latest -or $version -gt $latest) {
                $latest = $version
            }
        }
    }
    return $latest
}

function Assert-Clean {
    if (Get-GitOutput @('status', '--porcelain')) {
        throw 'The working tree has uncommitted changes. Commit or stash them first.'
    }
}

function Get-Branch {
    return [string](Get-GitOutput @('rev-parse', '--abbrev-ref', 'HEAD'))
}

function Invoke-Bump {
    if (-not $Part) {
        throw 'Choose what to bump: pwsh ./release.ps1 bump patch|minor|major'
    }
    Assert-Clean
    if ((Get-Branch) -eq 'main') {
        throw 'Run bump on a branch; main takes changes only through pull requests.'
    }
    Invoke-Checked git @('fetch', '--quiet', '--tags', 'origin')

    $current = [version](Get-CurrentVersion)
    $latest = Get-LatestTag
    if ($null -ne $latest -and $latest -gt $current) {
        throw "The latest tag v$latest is newer than the app version $current"
    }
    $next = switch ($Part) {
        'patch' { '{0}.{1}.{2}' -f $current.Major, $current.Minor, ($current.Build + 1) }
        'minor' { '{0}.{1}.0' -f $current.Major, ($current.Minor + 1) }
        'major' { '{0}.0.0' -f ($current.Major + 1) }
    }
    if (& git tag --list "v$next") {
        throw "Tag v$next already exists"
    }

    Write-Host "Bumping $current -> $next"
    $config = [regex]::Replace((Read-Text $configPath), $configPattern, "  `"version`": `"$next`",")
    $cargo = [regex]::Replace((Read-Text $cargoPath), $cargoPattern, "version = `"$next`"")
    Write-Text $configPath $config
    Write-Text $cargoPath $cargo
    Invoke-Checked cargo @('update', '--workspace', '--quiet')

    Invoke-Checked git @('add', '--', $configPath, $cargoPath, 'Cargo.lock')
    Invoke-Checked git @('commit', '--quiet', '-m', "chore(release): bump version to $next")
    Write-Host "Committed v$next on $(Get-Branch). Push it, open a pull request, and after the merge run: pwsh ./release.ps1 tag"
}

function Invoke-Tag {
    Assert-Clean
    if ((Get-Branch) -ne 'main') {
        throw 'Run tag on main after the version bump is merged.'
    }
    Invoke-Checked git @('fetch', '--quiet', '--tags', 'origin', 'main')
    $head = Get-GitOutput @('rev-parse', 'HEAD')
    $remote = Get-GitOutput @('rev-parse', 'origin/main')
    if ($head -ne $remote) {
        throw 'Local main differs from origin/main. Run git pull first.'
    }

    $version = Get-CurrentVersion
    $tag = "v$version"
    if ((& git tag --list $tag) -or (Get-GitOutput @('ls-remote', '--tags', 'origin', "refs/tags/$tag"))) {
        throw "Tag $tag already exists. Bump the version first: pwsh ./release.ps1 bump patch|minor|major"
    }
    $latest = Get-LatestTag
    if ($null -ne $latest -and [version]$version -le $latest) {
        throw "Version $version is not newer than the latest tag v$latest"
    }

    Invoke-Checked git @('tag', $tag)
    Invoke-Checked git @('push', 'origin', $tag)
    Write-Host "Pushed $tag. The Release workflow creates a draft GitHub Release."
}

switch ($Command) {
    'bump' { Invoke-Bump }
    'tag' { Invoke-Tag }
}
