param([string]$Project)
$root=Split-Path -Parent $PSScriptRoot
$optional=Join-Path $root 'target\engines\Spice64\bin\ngspice_con.exe'
if(!$env:NGSPICE -and (Test-Path -LiteralPath $optional)){$env:NGSPICE=$optional}
$gui=Join-Path $root 'target\release\pcbworkbench-gui.exe'
if($Project){ & $gui $Project }else{ & $gui }
