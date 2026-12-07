; Harpe per-user Windows installer (Inno Setup 6).
; It wraps the portable zip: same files, no shortcut, no service, no auto-start.
; The only registry write outside the uninstaller is the user PATH.

#ifndef Version
  #define Version "0.0.0"
#endif

#ifndef SourceDir
  #define SourceDir ".."
#endif

[Setup]
AppId={{4E7B2C9A-1D3F-4A6B-8C5E-9F0A2B7D4C61}
AppName=Harpe
AppVersion={#Version}
AppPublisher=Magamex
AppPublisherURL=https://github.com/Magamex/harpe
AppSupportURL=https://github.com/Magamex/harpe
DefaultDirName={localappdata}\Programs\Harpe
DefaultGroupName=Harpe
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
ChangesEnvironment=yes
UninstallDisplayIcon={app}\harpe.exe
OutputDir=..\target\package
OutputBaseFilename=harpe-v{#Version}-windows-x86_64-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: recursesubdirs createallsubdirs ignoreversion

[Code]
{ PATH handling. Compare entries case-insensitively, ignoring surrounding
  spaces and a trailing backslash; preserve every other entry and every
  %VARIABLE% literally. Never delete the Path value itself. }

function NormalizeEntry(const Value: String): String;
var
  Text: String;
begin
  Text := Trim(Value);
  while (Length(Text) > 1) and (Text[Length(Text)] = '\') do
    Delete(Text, Length(Text), 1);
  Result := Lowercase(Text);
end;

function SameEntry(const Left, Right: String): Boolean;
begin
  Result := CompareText(NormalizeEntry(Left), NormalizeEntry(Right)) = 0;
end;

function PathHasEntry(const Path, Entry: String): Boolean;
var
  Start, Index: Integer;
begin
  Result := False;
  Start := 1;
  for Index := 1 to Length(Path) + 1 do
  begin
    if (Index > Length(Path)) or (Path[Index] = ';') then
    begin
      if SameEntry(Copy(Path, Start, Index - Start), Entry) then
      begin
        Result := True;
        Exit;
      end;
      Start := Index + 1;
    end;
  end;
end;

function AddPathEntry(const Path, Entry: String): String;
begin
  if PathHasEntry(Path, Entry) then
    Result := Path
  else if Path = '' then
    Result := Entry
  else
    { Always add a separator. If Path already ends in ';', this creates one
      empty entry while installed, but the uninstaller then restores the
      original trailing separator exactly. }
    Result := Path + ';' + Entry;
end;

function RemovePathEntry(const Path, Entry: String): String;
var
  Start, Index: Integer;
  Part: String;
  First: Boolean;
begin
  Result := '';
  First := True;
  Start := 1;
  for Index := 1 to Length(Path) + 1 do
  begin
    if (Index > Length(Path)) or (Path[Index] = ';') then
    begin
      Part := Copy(Path, Start, Index - Start);
      if not SameEntry(Part, Entry) then
      begin
        if not First then
          Result := Result + ';';
        Result := Result + Part;
        First := False;
      end;
      Start := Index + 1;
    end;
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Path, NewPath: String;
  Exists: Boolean;
begin
  if CurStep = ssPostInstall then
  begin
    Exists := RegQueryStringValue(HKCU, 'Environment', 'Path', Path);
    if not Exists then
      Path := '';
    NewPath := AddPathEntry(Path, ExpandConstant('{app}'));
    if (not Exists) or (NewPath <> Path) then
      RegWriteExpandStringValue(HKCU, 'Environment', 'Path', NewPath);
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Path, NewPath: String;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    if RegQueryStringValue(HKCU, 'Environment', 'Path', Path) then
    begin
      NewPath := RemovePathEntry(Path, ExpandConstant('{app}'));
      if NewPath <> Path then
        RegWriteExpandStringValue(HKCU, 'Environment', 'Path', NewPath);
    end;
  end;
end;
