; The installer for Windows, for Inno Setup 7: `ci\package-windows.ps1` compiles it.
; It installs for one user and never asks for an administrator. ci\test-installer.ps1 tests it.
#ifndef Version
  #error Give the version with /DVersion=
#endif
; The updater finds this entry of Windows by its name: see `LISTED` in the adapters.
#ifndef Id
  #define Id "Pr00fview"
#endif
; What lists the programs that run; the test gives one that does not exist.
#ifndef Locator
  #define Locator "WbemScripting.SWbemLocator"
#endif

[Setup]
AppId={#Id}
AppName={#Id}
AppVersion={#Version}
AppVerName={#Id}
AppPublisher=Pr00fview
AppPublisherURL=https://github.com/Manuhhhh/pr00fview
VersionInfoVersion={#Version}
PrivilegesRequired=lowest
DefaultDirName={autopf}\{#Id}
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
; Programs that run are set aside instead: closing them would end the terminals of the user.
CloseApplications=no
SetupIconFile=..\assets\pr00fview.ico
UninstallDisplayIcon={app}\pr00fview.exe
WizardStyle=modern
Compression=lzma2
SolidCompression=yes
OutputDir=..\dist\release

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "es"; MessagesFile: "compiler:Languages\Spanish.isl"

[CustomMessages]
en.InUse=%1 could not be replaced. Close Pr00fview and try again.
es.InUse=No se pudo reemplazar %1. Cierre Pr00fview e inténtelo de nuevo.
en.Running=Pr00fview is running. Uninstalling closes its windows, ends its terminals and loses what is not saved.%n%nContinue?
es.Running=Pr00fview está en uso. Al desinstalarlo se cierran sus ventanas, terminan sus terminales y se pierde lo que no se guardó.%n%n¿Continuar?
en.StillRunning=Pr00fview could not be closed. Close it and try again.
es.StillRunning=No se pudo cerrar Pr00fview. Ciérrelo e inténtelo de nuevo.

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "..\dist\windows\pr00fview.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\dist\windows\pr00fview.com"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE-APACHE"; DestDir: "{app}"
Source: "..\LICENSE-MIT"; DestDir: "{app}"

[Icons]
Name: "{autoprograms}\{#Id}"; Filename: "{app}\pr00fview.exe"
Name: "{autodesktop}\{#Id}"; Filename: "{app}\pr00fview.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\pr00fview.exe"; Description: "{cm:LaunchProgram,{#Id}}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; What updates left because it was running.
Type: files; Name: "{app}\pr00fview.exe.old*"
Type: files; Name: "{app}\pr00fview.com.old*"

[Code]
var
  Aside: array[0..1] of String;
  Installed: Boolean;

{ The program that opens the window and the one for a terminal. }
function Target(I: Integer): String;
begin
  if I = 0 then
    Result := ExpandConstant('{app}\pr00fview.exe')
  else
    Result := ExpandConstant('{app}\pr00fview.com');
end;

{ A program that runs cannot be written, but it can be renamed, as the updater does. }
function SetAside(const Path: String): String;
var
  N: Integer;
begin
  for N := 0 to 99 do begin
    Result := Path + '.old' + IntToStr(N);
    if not FileExists(Result) then begin
      if not RenameFile(Path, Result) then
        Result := '';
      Exit;
    end;
  end;
  Result := '';
end;

procedure PutBack;
var
  I: Integer;
begin
  for I := 0 to 1 do
    if Aside[I] <> '' then begin
      DeleteFile(Target(I));
      if RenameFile(Aside[I], Target(I)) then
        Aside[I] := ''
      else
        Log('Not put back: ' + Aside[I]);
    end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  I: Integer;
begin
  Result := '';
  for I := 0 to 1 do
    if FileExists(Target(I)) then begin
      Aside[I] := SetAside(Target(I));
      if Aside[I] = '' then begin
        Result := FmtMessage(CustomMessage('InUse'), [Target(I)]);
        PutBack;
        Exit;
      end;
    end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  I: Integer;
begin
  if CurStep = ssPostInstall then begin
    Installed := True;
    { One that still runs stays until Pr00fview looks for updates. }
    for I := 0 to 1 do
      if Aside[I] <> '' then
        DeleteFile(Aside[I]);
  end;
end;

procedure DeinitializeSetup;
begin
  if not Installed then
    PutBack;
end;

{ How many programs of this folder cannot be written, as happens while they run. }
function Held: Integer;
var
  Entry: TFindRec;
  Folder: String;
begin
  Result := 0;
  Folder := ExpandConstant('{app}\');
  { Also those set aside by an update, such as pr00fview.exe.old0. }
  if FindFirst(Folder + 'pr00fview.*', Entry) then
    try
      repeat
        try
          TFileStream.Create(Folder + Entry.Name, fmOpenReadWrite).Free;
        except
          Log('In use: ' + Entry.Name);
          Result := Result + 1;
        end;
      until not FindNext(Entry);
    finally
      FindClose(Entry);
    end;
end;

{ How many programs of this folder run, after asking them to end if Stop. }
function Listed(Stop: Boolean): Integer;
var
  Locator, Service, Found, Process: Variant;
  Folder, Path: String;
  I: Integer;
begin
  Result := 0;
  Folder := Lowercase(ExpandConstant('{app}\pr00fview.'));
  Locator := CreateOleObject('{#Locator}');
  Service := Locator.ConnectServer('.', 'root\cimv2');
  Found := Service.ExecQuery('SELECT * FROM Win32_Process WHERE Name LIKE ''pr00fview.%''');
  for I := 0 to Found.Count - 1 do begin
    Process := Found.ItemIndex(I);
    if not VarIsNull(Process.ExecutablePath) then begin
      Path := Process.ExecutablePath;
      if Pos(Folder, Lowercase(Path)) = 1 then begin
        Result := Result + 1;
        if Stop then
          try
            Process.Terminate();
          except
            Log('Not ended: ' + GetExceptionMessage);
          end;
      end;
    end;
  end;
end;

{ The same without that list, which Windows may have disabled or damaged: then none is ended,
  and the user is told to close them. }
function Running(Stop: Boolean): Integer;
begin
  try
    Result := Listed(Stop);
  except
    Log('Programs not listed: ' + GetExceptionMessage);
    Result := Held;
  end;
end;

function InitializeUninstall: Boolean;
var
  Tries: Integer;
begin
  Result := Running(False) = 0;
  if Result then
    Exit;
  { In silence nothing is closed, unless the command line says so. }
  if (Pos('/CLOSERUNNING', Uppercase(GetCmdTail)) = 0) and
     (SuppressibleMsgBox(CustomMessage('Running'), mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) <> IDYES) then
    Exit;
  { A window starts its terminal service again, so this looks until none is left. }
  for Tries := 1 to 20 do begin
    if Running(True) = 0 then begin
      Result := True;
      Exit;
    end;
    Sleep(500);
  end;
  SuppressibleMsgBox(CustomMessage('StillRunning'), mbError, MB_OK, IDOK);
end;
