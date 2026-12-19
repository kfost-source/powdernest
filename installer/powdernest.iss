; PowderNest installer (Inno Setup 6). Built by build.ps1, which passes
; /DAppVersion=<version> and /DStage=<folder with the files to install>.
;
; Per-user install: no administrator rights, files under
; %LOCALAPPDATA%\Programs\PowderNest, a Start menu entry, and a clean
; uninstall. Settings, caches and logs live in %LOCALAPPDATA%\PowderNest and
; are never written to the install directory.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef Stage
  #define Stage "..\dist\stage"
#endif
#ifndef OutDir
  #define OutDir "..\dist"
#endif

[Setup]
AppId={{6E0B7C52-8A6B-4B0A-9E6D-5B0E1F0C7A31}
AppName=PowderNest
AppVersion={#AppVersion}
AppVerName=PowderNest {#AppVersion}
AppPublisher=PowderNest
VersionInfoVersion={#AppVersion}
VersionInfoProductName=PowderNest
VersionInfoDescription=PowderNest setup
DefaultDirName={autopf}\PowderNest
DefaultGroupName=PowderNest
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19041
OutputDir={#OutDir}
OutputBaseFilename=PowderNest-Setup-{#AppVersion}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
UninstallDisplayName=PowderNest {#AppVersion}
UninstallDisplayIcon={app}\PowderNest.exe
ChangesEnvironment=yes
CloseApplications=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "addtopath"; Description: "Add the command-line tool (pnest) to my PATH"; GroupDescription: "Command line:"
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: unchecked

[Files]
Source: "{#Stage}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\PowderNest"; Filename: "{app}\PowderNest.exe"; WorkingDir: "{userdocs}"
Name: "{autodesktop}\PowderNest"; Filename: "{app}\PowderNest.exe"; WorkingDir: "{userdocs}"; Tasks: desktopicon

[Run]
Filename: "{app}\PowderNest.exe"; Description: "Start PowderNest"; Flags: nowait postinstall skipifsilent

[Code]
const
  EnvKey = 'Environment';

function PathContains(const Dir: string): Boolean;
var
  Paths: string;
begin
  Result := False;
  if RegQueryStringValue(HKEY_CURRENT_USER, EnvKey, 'Path', Paths) then
    Result := Pos(';' + Uppercase(Dir) + ';', ';' + Uppercase(Paths) + ';') > 0;
end;

procedure AddToPath(const Dir: string);
var
  Paths: string;
begin
  if PathContains(Dir) then
    exit;
  if not RegQueryStringValue(HKEY_CURRENT_USER, EnvKey, 'Path', Paths) then
    Paths := '';
  if (Paths <> '') and (Paths[Length(Paths)] <> ';') then
    Paths := Paths + ';';
  RegWriteExpandStringValue(HKEY_CURRENT_USER, EnvKey, 'Path', Paths + Dir);
end;

procedure RemoveFromPath(const Dir: string);
var
  Paths, Item, Rest, NewPaths: string;
  P: Integer;
begin
  if not RegQueryStringValue(HKEY_CURRENT_USER, EnvKey, 'Path', Paths) then
    exit;
  Rest := Paths;
  NewPaths := '';
  while Rest <> '' do
  begin
    P := Pos(';', Rest);
    if P = 0 then
    begin
      Item := Rest;
      Rest := '';
    end
    else
    begin
      Item := Copy(Rest, 1, P - 1);
      Rest := Copy(Rest, P + 1, Length(Rest));
    end;
    if (Item <> '') and (Uppercase(Item) <> Uppercase(Dir)) then
    begin
      if NewPaths <> '' then
        NewPaths := NewPaths + ';';
      NewPaths := NewPaths + Item;
    end;
  end;
  if NewPaths <> Paths then
    RegWriteExpandStringValue(HKEY_CURRENT_USER, EnvKey, 'Path', NewPaths);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('addtopath') then
    AddToPath(ExpandConstant('{app}'));
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  DataDir: string;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    RemoveFromPath(ExpandConstant('{app}'));
    DataDir := ExpandConstant('{localappdata}\PowderNest');
    if DirExists(DataDir) then
    begin
      { Settings, caches and logs. Keep them on a silent uninstall unless
        /REMOVEDATA was given; otherwise ask. }
      if UninstallSilent then
      begin
        if Pos('/REMOVEDATA', Uppercase(GetCmdTail)) > 0 then
          DelTree(DataDir, True, True, True);
      end
      else if MsgBox('Also remove your PowderNest settings, caches and logs?' + #13#10 + DataDir, mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
        DelTree(DataDir, True, True, True);
    end;
  end;
end;
