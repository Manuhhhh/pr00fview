# Puts what a user needs in dist\windows and the files of a release in dist\release, from `cargo build --release --locked -p pr00fview`.
# pr00fview.exe opens no console. pr00fview.com is the same program marked for the terminal, where
# typing `pr00fview` finds it first: the shell waits for it and gets its output and exit code.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$dist = Join-Path $root 'dist\windows'
New-Item -ItemType Directory -Force $dist | Out-Null
$program = [IO.File]::ReadAllBytes((Join-Path $root 'target\release\pr00fview.exe'))
# The subsystem is at offset 92 of the PE headers, whose place is written at 0x3C.
$at = [BitConverter]::ToInt32($program, 0x3C) + 92
if ($program[$at] -ne 2) { throw 'pr00fview.exe is not marked as a program with windows' }
[IO.File]::WriteAllBytes((Join-Path $dist 'pr00fview.exe'), $program)
$program[$at] = 3
[IO.File]::WriteAllBytes((Join-Path $dist 'pr00fview.com'), $program)

$release = Join-Path $root 'dist\release'
New-Item -ItemType Directory -Force $release | Out-Null
Remove-Item (Join-Path $release 'Pr00fview-*') -ErrorAction SilentlyContinue
$manifest = [IO.File]::ReadAllText((Join-Path $root 'Cargo.toml'))
if ($manifest -notmatch '(?ms)^\[workspace\.package\][^\[]*?^version *= *"([^"]+)"') { throw 'no version in Cargo.toml' }
$version = $Matches[1]
$name = Join-Path $release "Pr00fview-$version-x86_64"
# The updater downloads these two; the zip is for whoever installs it by hand.
Copy-Item (Join-Path $dist 'pr00fview.exe') "$name.exe"
Copy-Item (Join-Path $dist 'pr00fview.com') "$name.com"
$files = 'pr00fview.exe', 'pr00fview.com' | ForEach-Object { Join-Path $dist $_ }
$files += 'LICENSE-APACHE', 'LICENSE-MIT' | ForEach-Object { Join-Path $root $_ }
Compress-Archive -Path $files -DestinationPath "$name-windows.zip"

# The installer, with the Inno Setup of this user or of the computer.
$iscc = "$env:LOCALAPPDATA\Programs", $env:ProgramFiles, ${env:ProgramFiles(x86)} |
    ForEach-Object { Join-Path $_ 'Inno Setup 7\ISCC.exe' } | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup 7 was not found, so there is no installer: https://jrsoftware.org/isdl.php' }
& $iscc /Qp "/DVersion=$version" "/F$(Split-Path $name -Leaf)-setup" (Join-Path $PSScriptRoot 'installer.iss')
if ($LASTEXITCODE -ne 0) { throw 'the installer did not compile' }
