$ErrorActionPreference = 'Stop'

$checkout = $env:GITHUB_WORKSPACE
$head = git -C $checkout rev-parse --verify HEAD
if ($LASTEXITCODE -ne 0 -or !$head) { throw 'Cannot identify the checked-out commit' }

$local = [Environment]::GetFolderPath([Environment+SpecialFolder]::LocalApplicationData)
if (!$local) { throw 'Local application data directory is unavailable' }
$volume = [IO.DriveInfo]::new([IO.Path]::GetPathRoot($local))
if ($volume.DriveType -ne [IO.DriveType]::Fixed -or $volume.DriveFormat -cne 'NTFS') {
    throw 'Windows compiler verification requires a local NTFS volume'
}

$staging = Join-Path $local ('oxid-ci-' + [IO.Path]::GetRandomFileName())
$source = Join-Path $staging 'source'
$temp = Join-Path $staging 'temp'
[void][IO.Directory]::CreateDirectory($temp)
git -C $checkout -c core.longpaths=true worktree add --detach $source $head
if ($LASTEXITCODE -ne 0) { throw 'Cannot stage the checked-out source on NTFS' }
$stagedHead = git -C $source rev-parse --verify HEAD
if ($LASTEXITCODE -ne 0 -or $stagedHead -cne $head) { throw 'The staged checkout has a different commit' }

$checkoutVolume = [IO.DriveInfo]::new([IO.Path]::GetPathRoot($checkout))
Write-Host "Staged $head on $($volume.Name) ($($volume.DriveFormat)); runner checkout is on $($checkoutVolume.Name) ($($checkoutVolume.DriveFormat))."
Add-Content -LiteralPath $env:GITHUB_OUTPUT -Value @(
    "source=$($source.Replace('\', '/'))", "temp=$($temp.Replace('\', '/'))"
) -Encoding utf8
Add-Content -LiteralPath $env:GITHUB_ENV -Value @("TEMP=$temp", "TMP=$temp") -Encoding utf8
