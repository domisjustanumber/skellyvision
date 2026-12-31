# Asks for administrator rights. Starts the disk snapshot task of Windows, and 45 s later its automatic maintenance.
$log = Join-Path $PSScriptRoot 'maintenance.log'
Set-Content $log "prompt $(Get-Date -Format HH:mm:ss.fff)"
$cmd = "function L(`$t){Add-Content '$log' (`$t+' '+(Get-Date -Format HH:mm:ss.fff))}; L 'snapshot task start'; try{`$s=New-Object -ComObject Schedule.Service; `$s.Connect(); `$k=`$s.GetFolder('\Microsoft\Windows\Setup').GetTask('PITRTask'); `$null=`$k.RunEx(`$null,2,0,`$null); Start-Sleep 5; L ('snapshot task result '+`$k.LastTaskResult+' last run '+`$k.LastRunTime)}catch{L ('error '+`$_)}; Start-Sleep 40; L 'maintenance start'; MSchedExe.exe Start; L ('maintenance exit '+`$LASTEXITCODE)"
try { Start-Process powershell.exe -Verb RunAs -ArgumentList '-NoProfile','-Command',$cmd -ErrorAction Stop; Add-Content $log "approved $(Get-Date -Format HH:mm:ss.fff)" } catch { Add-Content $log "not approved: $_" }
