# User-invoked only. Does not change Explorer, desktop, drive verbs or Win+E.
[CmdletBinding()]
param(
 [Parameter(Mandatory=$true)][ValidateSet('Enable','Restore','SelfTest')][string]$Action,
 [string]$AppPath = (Join-Path $PSScriptRoot 'FolioTrail.exe')
)
$ErrorActionPreference='Stop'
$verb='io.github.ayanamilmy.FolioTrail.open'
$root=[Microsoft.Win32.Registry]::CurrentUser
function Set-FolioTrailDirectoryVerb([string]$KeyPath,[string]$ExePath){
    $item=Get-Item -LiteralPath $ExePath
    if($item.PSIsContainer -or $item.Name -notin @('app-win.exe','FolioTrail.exe') -or $item.FullName -notmatch '^[a-zA-Z]:\\' -or $item.FullName.Contains('%')){throw 'Use a local FolioTrail executable'}
    $shell=$root.CreateSubKey($KeyPath)
    try{
        if($shell.GetValueNames() -contains '' -or $shell.GetSubKeyNames() -contains $verb){throw 'A user override or conflicting verb exists. No replacement attempted.'}
        $cmd='"'+$item.FullName+'" "%1"'
        $key=$shell.CreateSubKey($verb)
        try{
            $key.SetValue('FolioTrailCommand',$cmd)
            $command=$key.CreateSubKey('command')
            try{$command.SetValue('',$cmd)}finally{$command.Dispose()}
        }finally{$key.Dispose()}
        if($shell.GetValueNames() -contains ''){throw 'Default changed during setup'}
        $shell.SetValue('',$verb)
    }finally{$shell.Dispose()}
}
function Restore-FolioTrailDirectoryVerb([string]$KeyPath){
    $shell=$root.OpenSubKey($KeyPath,$true)
    if(!$shell){return}
    try{
        if($shell.GetValue('') -ne $verb){throw 'FolioTrail does not own the default'}
        $key=$shell.OpenSubKey($verb,$true)
        if(!$key){throw 'Missing verb'}
        try{
            $cmd=$key.OpenSubKey('command',$true)
            if(!$cmd){throw 'Missing command'}
            try{
                if($key.ValueCount -ne 1 -or $key.SubKeyCount -ne 1 -or $cmd.ValueCount -ne 1 -or $cmd.SubKeyCount -ne 0 -or !$key.GetValue('FolioTrailCommand') -or $key.GetValue('FolioTrailCommand') -cne $cmd.GetValue('')){throw 'Verb changed. Refusing removal.'}
                $shell.DeleteValue('')
                $cmd.DeleteValue('')
            }finally{$cmd.Dispose()}
            $key.DeleteSubKey('command')
            $key.DeleteValue('FolioTrailCommand')
        }finally{$key.Dispose()}
        $shell.DeleteSubKey($verb)
    }finally{$shell.Dispose()}
}
$path='Software\Classes\Directory\shell'
switch($Action){
 'Enable'{Set-FolioTrailDirectoryVerb $path $AppPath}
 'Restore'{Restore-FolioTrailDirectoryVerb $path}
 'SelfTest'{
    $testPath='Software\FolioTrailTest-'+[guid]::NewGuid().ToString('N')
    Set-FolioTrailDirectoryVerb $testPath $AppPath
    $refused=$false
    try{Set-FolioTrailDirectoryVerb $testPath $AppPath}catch{$refused=$true}
    if(!$refused){throw 'Double install allowed'}
    Restore-FolioTrailDirectoryVerb $testPath
    $k=$root.OpenSubKey($testPath)
    try{if($k.ValueCount -or $k.SubKeyCount){throw 'Residual test keys'}}finally{$k.Dispose()}
    $root.DeleteSubKey($testPath)
    Write-Output 'Isolated install, duplicate rejection and restore passed'
 }
}
