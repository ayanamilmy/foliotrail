# Explicit, side-by-side update. Never launch or overwrite a downloaded program.
[CmdletBinding()]
param([Parameter(Mandatory=$true)][string]$Destination,[string]$Tag)
$ErrorActionPreference='Stop'
$base='https://api.github.com/repos/ayanamilmy/foliotrail/releases'
function Read-FolioTrailUrl([string]$Url,[string]$Out){
    $curl=Join-Path ([Environment]::SystemDirectory) 'curl.exe'
    & $curl -q --proto '=https' --proto-redir '=https' --max-time 120 --max-filesize 134217728 -fsSL -o $Out $Url
    if($LASTEXITCODE -ne 0){throw 'Download failed'}
}
$dir=New-Item -ItemType Directory -Path $Destination -ErrorAction Stop
$manifest=Join-Path $dir.FullName 'versions.json'
Read-FolioTrailUrl $base $manifest
$versions=Get-Content -Raw -LiteralPath $manifest|ConvertFrom-Json
$version=$versions | Where-Object { !$_.draft -and (!$Tag -or $_.tag_name -ceq $Tag) } | Sort-Object published_at -Descending | Select-Object -First 1
if(!$version -or $version.tag_name -notmatch '^v[0-9a-zA-Z._-]+$'){throw 'Release not found'}
$filename='FolioTrail-Windows-x64.zip'
foreach($asset in @($filename,"$filename.sha256")){
    $url="https://github.com/ayanamilmy/foliotrail/releases/download/$($version.tag_name)/$asset"
    if($version.assets.browser_download_url -cnotcontains $url){throw 'Unexpected release asset'}
    Read-FolioTrailUrl $url (Join-Path $dir.FullName $asset)
}
$zip=Join-Path $dir.FullName $filename
$sha=((Get-Content -Raw -LiteralPath "$zip.sha256") -split '\s+')[0]
if($sha -notmatch '^[A-Fa-f0-9]{64}$' -or (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ne $sha){throw 'SHA256 mismatch'}
Add-Type -AssemblyName System.IO.Compression.FileSystem
$archive=[IO.Compression.ZipFile]::OpenRead($zip)
try{
    $required=@('FolioTrail.exe','shell-host-win.exe','elev-worker-win.exe')
    $names=@($required)+@('LICENSE','README.md','README.zh-CN.md','trail.exe','DirectoryHandler.ps1','Get-FolioTrail.ps1','USAGE.md')
    $seen=@{}
    foreach($entry in $archive.Entries){
        if($entry.FullName -notin $names -or $seen.ContainsKey($entry.FullName) -or $entry.Length -gt 128MB){throw 'Unexpected archive contents'}
        $seen[$entry.FullName]=$true
    }
    foreach($name in $required){if(!$seen.ContainsKey($name)){throw 'Incomplete build'}}
    foreach($entry in $archive.Entries){
        $path=Join-Path $dir.FullName $entry.FullName
        [IO.Compression.ZipFileExtensions]::ExtractToFile($entry,$path,$false)
        if($entry.FullName -match '\.(exe|ps1)$'){
            Set-Content -LiteralPath $path -Stream Zone.Identifier -Value "[ZoneTransfer]\r\nZoneId=3".Replace('\r\n',[Environment]::NewLine)
            Get-AuthenticodeSignature -LiteralPath $path | Select-Object Path,Status
        }
    }
}finally{$archive.Dispose()}
Write-Output "Staged $($version.tag_name) $sha. Verify publisher before use."
