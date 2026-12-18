# A warm-shell probe. Only close the window for the unique directory we created.
$ErrorActionPreference='Stop'
$path=Join-Path ([IO.Path]::GetTempPath()) ("FolioTrail-probe-"+[guid]::NewGuid().ToString('N'))
$folder=New-Item -ItemType Directory -Path $path
$file=Join-Path $folder.FullName 'sample.txt'
[IO.File]::WriteAllText($file,'fixture')
$shell=New-Object -ComObject Shell.Application
$clock=[Diagnostics.Stopwatch]::StartNew()
try{
    $shell.Explore($folder.FullName)
    do{
        foreach($window in $shell.Windows()){
            if($window.LocationURL -and ([uri]$window.LocationURL).LocalPath -eq $folder.FullName -and !$window.Busy -and $window.Document.Folder.Items().Count -eq 1){
                $clock.Stop()
                [pscustomobject]@{app='Explorer';metric='warm Shell.Explore to namespace reporting one item';ms=$clock.Elapsed.TotalMilliseconds;version=(Get-Item "$env:WINDIR\explorer.exe").VersionInfo.FileVersion}|ConvertTo-Json -Compress
                if(([uri]$window.LocationURL).LocalPath -eq $folder.FullName){$window.Quit()}
                return
            }
        }
        Start-Sleep -Milliseconds 15
    }while($clock.Elapsed.TotalSeconds -lt 12)
    throw 'Explorer namespace timeout'
}finally{
    if([IO.File]::ReadAllText($file) -ceq 'fixture'){[IO.File]::Delete($file)}
    [IO.Directory]::Delete($folder.FullName,$false)
}
