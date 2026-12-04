param([Parameter(Mandatory)][scriptblock]$Check)

$ErrorActionPreference = 'Stop'
$previousTemp = $env:TEMP
$previousTmp = $env:TMP
$scratch = $null
$image = $null

try {
    $temp = $env:RUNNER_TEMP
    $drive = [IO.DriveInfo]::new([IO.Path]::GetPathRoot($temp))
    if ($drive.DriveType -ne [IO.DriveType]::Fixed -or $drive.DriveFormat -cne 'ReFS') {
        $scratch = Join-Path $previousTemp ('oxid-refs-' + [Guid]::NewGuid().ToString('N'))
        New-Item -ItemType Directory -Path $scratch | Out-Null
        $image = Join-Path $scratch 'workspace.vhdx'
        $commands = Join-Path $scratch 'attach.txt'
        @(
            "create vdisk file=`"$image`" maximum=4096 type=expandable"
            "select vdisk file=`"$image`""
            'attach vdisk'
        ) | Set-Content -LiteralPath $commands -Encoding ascii
        & "$env:SystemRoot\System32\diskpart.exe" /s $commands
        if ($LASTEXITCODE -ne 0) { throw 'Could not attach the temporary ReFS test disk.' }

        $mounted = Get-DiskImage -ImagePath $image
        if (!$mounted.Attached) { throw 'The temporary test disk is not attached.' }
        $disks = @($mounted | Get-Disk)
        if ($disks.Count -ne 1 -or $disks[0].IsBoot -or $disks[0].IsSystem -or $disks[0].PartitionStyle -ne 'RAW') {
            throw 'Expected one new virtual disk before formatting ReFS.'
        }
        $disk = $disks[0]
        if ($disk.IsOffline) { Set-Disk -InputObject $disk -IsOffline $false }
        $partition = $disk | Initialize-Disk -PartitionStyle GPT -PassThru |
            New-Partition -UseMaximumSize -AssignDriveLetter
        $volume = $partition | Format-Volume -FileSystem ReFS -NewFileSystemLabel 'Oxid ReFS CI' -Confirm:$false -Force
        if (!$volume.DriveLetter -or $volume.FileSystem -cne 'ReFS') {
            throw 'Could not mount the temporary volume as ReFS.'
        }
        $temp = Join-Path "$($volume.DriveLetter):\" 'oxid-projects'
        New-Item -ItemType Directory -Path $temp | Out-Null
        $drive = [IO.DriveInfo]::new([IO.Path]::GetPathRoot($temp))
    }

    if ($drive.DriveType -ne [IO.DriveType]::Fixed -or $drive.DriveFormat -cne 'ReFS') {
        throw 'Tests require a local ReFS volume.'
    }
    Write-Host "Running Windows project tests on ReFS ($($drive.Name))."
    $env:TEMP = $temp
    $env:TMP = $temp
    & $Check
} finally {
    $env:TEMP = $previousTemp
    $env:TMP = $previousTmp
    if ($image -and (Test-Path -LiteralPath $image -PathType Leaf)) {
        $mounted = Get-DiskImage -ImagePath $image -ErrorAction SilentlyContinue
        if ($mounted.Attached) { Dismount-DiskImage -ImagePath $image | Out-Null }
    }
    if ($scratch) { Remove-Item -LiteralPath $scratch -Recurse }
}
