# Tests the installer after `ci\package-windows.ps1`, under another name and in a folder of its own,
# so an installed Pr00fview is not touched.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$id = 'Pr00fview-installer-test'
$top = Join-Path $env:TEMP "$id-$PID"
$app = Join-Path $top 'app ñ'
$entry = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\${id}_is1"
$link = Join-Path ([Environment]::GetFolderPath('Programs')) "$id.lnk"
$started = @()

function Check($what, $holds) { if (-not $holds) { throw "FAILED: $what" }; "ok: $what" }
function Run($file, $more = @()) {
    $quiet = '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART'
    (Start-Process $file ($quiet + $more) -Wait -PassThru).ExitCode
}
function Install($version) { Run "$top\$version.exe" "/DIR=`"$app`"" }
function Same($name) {
    (Get-FileHash "$app\$name").Hash -eq (Get-FileHash "$root\dist\windows\$name").Hash
}
# Another program under the name of ours, which runs until it is ended.
function StandIn {
    Copy-Item "$env:SystemRoot\System32\ping.exe" "$app\pr00fview.exe" -Force
    $process = Start-Process "$app\pr00fview.exe" '-t', '127.0.0.1' -WindowStyle Hidden -PassThru
    $script:started += $process
    Start-Sleep 1
    if ($process.HasExited) { throw 'the stand-in did not run' }
    $process
}

New-Item -ItemType Directory $top | Out-Null
try {
    $iscc = "$env:LOCALAPPDATA\Programs", $env:ProgramFiles, ${env:ProgramFiles(x86)} |
        ForEach-Object { Join-Path $_ 'Inno Setup 7\ISCC.exe' } | Where-Object { Test-Path $_ } | Select-Object -First 1
    foreach ($version in '1.0.0', '1.1.0') {
        & $iscc /Qp "/DVersion=$version" "/DId=$id" "/O$top" "/F$version" "$PSScriptRoot\installer.iss"
        if ($LASTEXITCODE -ne 0) { throw 'the installer did not compile' }
    }

    Check 'it installs' ((Install '1.0.0') -eq 0)
    Check 'both programs are the packaged ones' ((Same 'pr00fview.exe') -and (Same 'pr00fview.com'))
    Check 'Windows lists it for this user' ((Get-ItemProperty $entry).DisplayVersion -eq '1.0.0')
    Check 'it is in the Start menu' (Test-Path $link)

    $process = StandIn
    Check 'it updates while the program runs' ((Install '1.1.0') -eq 0)
    Check 'the program that ran still runs' (-not $process.HasExited)
    Check 'the new program is in place' (Same 'pr00fview.exe')
    Check 'the one that runs was set aside' (Test-Path "$app\pr00fview.exe.old0")
    Check 'Windows lists the new version' ((Get-ItemProperty $entry).DisplayVersion -eq '1.1.0')

    # The second program cannot be renamed while it is open without sharing.
    $before = (Get-FileHash "$app\pr00fview.exe").Hash
    $held = [IO.File]::Open("$app\pr00fview.com", 'Open', 'Read', 'None')
    try { $code = Install '1.0.0' } finally { $held.Close() }
    Check 'it fails when a program cannot be replaced' ($code -ne 0)
    Check 'a failure leaves the first program' ((Get-FileHash "$app\pr00fview.exe").Hash -eq $before)
    Check 'a failure leaves the second program' (Same 'pr00fview.com')
    Check 'a failure leaves the listed version' ((Get-ItemProperty $entry).DisplayVersion -eq '1.1.0')

    $null = Run "$app\unins000.exe"
    Check 'uninstalling in silence spares what runs' ((-not $process.HasExited) -and (Same 'pr00fview.exe'))
    # The two programs that run are the one set aside and the one in its place.
    $second = StandIn
    $null = Run "$app\unins000.exe" '/CLOSERUNNING'
    Check 'uninstalling ends what runs when it is told to' ($process.HasExited -and $second.HasExited)
    # It goes on from a copy of itself for a moment.
    foreach ($wait in 1..40) { if (Test-Path $app) { Start-Sleep -Milliseconds 250 } }
    Check 'uninstalling leaves no files' (-not (Test-Path $app))
    Check 'uninstalling leaves no entry and no link' (-not ((Test-Path $entry) -or (Test-Path $link)))
    'installer: all checks passed'
} finally {
    $started | Where-Object { -not $_.HasExited } | ForEach-Object { $_.Kill(); $_.WaitForExit() }
    if (Test-Path "$app\unins000.exe") { $null = Run "$app\unins000.exe"; Start-Sleep 2 }
    Remove-Item -Recurse -Force $top -ErrorAction SilentlyContinue
}
