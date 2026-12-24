# Puts what a user needs in dist\windows, from `cargo build --release --locked -p pr00fview`.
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
