# The path of the Inno Setup 7 compiler of this user or of the computer.
$iscc = "$env:LOCALAPPDATA\Programs", $env:ProgramFiles, ${env:ProgramFiles(x86)} |
    ForEach-Object { Join-Path $_ 'Inno Setup 7\ISCC.exe' } | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup 7 was not found, and the installer needs it: https://jrsoftware.org/isdl.php' }
$iscc
