; ISCC receives PackageDir, DocCleanup, OutputDirPath, OutputName and AppVersion from the
; release build. Install only the staged package, never the Cargo output tree.
#define Product "OPCLook"
#define Client "opclook.exe"

[Setup]
AppId={#Product}
AppName={#Product}
AppVersion={#AppVersion}
AppPublisher=OPCLook contributors
AppPublisherURL=https://github.com/boogy777-lgtm/OPCLook
VersionInfoVersion={#AppVersion}
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
; Keep an update in the original scope (including per-user installs from 0.3.0).
UsePreviousPrivileges=yes
UsePreviousSetupType=yes
AlwaysShowComponentsList=yes
UsePreviousTasks=yes
ChangesEnvironment=yes
DefaultDirName={autopf}\{#Product}
DisableProgramGroupPage=yes
CloseApplications=no
RestartApplications=no
WizardStyle=modern
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\{#Client}
OutputDir={#OutputDirPath}
OutputBaseFilename={#OutputName}
Compression=lzma2
SolidCompression=yes
#ifdef SignTool
SignTool=signtool
SignedUninstaller=yes
#endif

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"

[CustomMessages]
english.Full=Full installation
russian.Full=Полная установка
english.Minimal=Minimal installation
russian.Minimal=Минимальная установка
english.Custom=Custom installation
russian.Custom=Выборочная установка
english.Client=OPCLook graphical client
russian.Client=Графический клиент OPCLook
english.Cli=Command-line client (opclook-cli)
russian.Cli=Консольный клиент (opclook-cli)
english.Helper=Network helper for OPC DA routes
russian.Helper=Сетевой помощник для маршрутов OPC DA
english.Docs=Documentation
russian.Docs=Документация
english.AddPath=Add the OPCLook CLI folder to PATH
russian.AddPath=Добавить папку консольного клиента OPCLook в PATH
english.PathError=Could not update PATH. Check the Windows environment variables.
russian.PathError=Не удалось обновить PATH. Проверьте переменные среды Windows.
english.CloseClient=Close OPCLook and retry the update.
russian.CloseClient=Закройте OPCLook и повторите обновление.
english.RemoveError=Could not remove this file: %1
russian.RemoveError=Не удалось удалить файл %1

[Types]
; The first type is the default on a clean machine and for pre-component installs.
Name: "full"; Description: "{cm:Full}"
Name: "minimal"; Description: "{cm:Minimal}"
Name: "custom"; Description: "{cm:Custom}"; Flags: iscustom

[Components]
Name: "main"; Description: "{cm:Client}"; Types: full minimal custom; Flags: fixed
Name: "cli"; Description: "{cm:Cli}"; Types: full; Flags: disablenouninstallwarning
Name: "nethelper"; Description: "{cm:Helper}"; Types: full; Flags: disablenouninstallwarning
Name: "docs"; Description: "{cm:Docs}"; Types: full; Flags: disablenouninstallwarning

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "addtopath"; Description: "{cm:AddPath}"; Components: cli; Flags: unchecked

[Files]
; Only tracked package files are removed on uninstall. Settings and PKI stay in AppData.
Source: "{#PackageDir}\{#Client}"; DestDir: "{app}"; Components: main; Flags: ignoreversion
Source: "{#PackageDir}\LICENSE"; DestDir: "{app}"; Components: main; Flags: ignoreversion
Source: "{#PackageDir}\THIRD-PARTY-LICENSES.html"; DestDir: "{app}"; Components: main; Flags: ignoreversion
Source: "{#PackageDir}\opclook-cli.exe"; DestDir: "{app}"; Components: cli; Flags: ignoreversion
Source: "{#PackageDir}\opclook-nethelper.exe"; DestDir: "{app}"; Components: nethelper; Flags: ignoreversion
Source: "{#PackageDir}\nethelper.manifest"; DestDir: "{app}"; Components: nethelper; Flags: ignoreversion
Source: "{#PackageDir}\README.md"; DestDir: "{app}"; Components: docs; Flags: ignoreversion
Source: "{#PackageDir}\docs\*"; DestDir: "{app}\docs"; Components: docs; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{autoprograms}\{#Product}"; Filename: "{app}\{#Client}"; WorkingDir: "{app}"
Name: "{autodesktop}\{#Product}"; Filename: "{app}\{#Client}"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#Client}"; Description: "{cm:LaunchProgram,{#Product}}"; WorkingDir: "{app}"; Flags: postinstall nowait skipifsilent runasoriginaluser
Filename: "{app}\{#Client}"; WorkingDir: "{app}"; Flags: nowait runasoriginaluser; Check: RestartAfterUpdate

[Code]
const
  UninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{#Product}_is1';
  PathMarker = 'OPCLook: PATH entry';

var
  OldComponents, OldTasks, PathState: String;

function RestartAfterUpdate: Boolean;
begin
  Result := WizardSilent and (ExpandConstant('{param:RESTART|0}') = '1');
end;

function OpenProcess(Access: Cardinal; Inherit: BOOL; PID: Cardinal): THandle;
  external 'OpenProcess@kernel32.dll stdcall';
function WaitForSingleObject(Handle: THandle; Milliseconds: Cardinal): Cardinal;
  external 'WaitForSingleObject@kernel32.dll stdcall';
function CloseHandle(Handle: THandle): BOOL;
  external 'CloseHandle@kernel32.dll stdcall';

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  PID: Integer;
  Handle: THandle;
begin
  Result := '';
  if not RestartAfterUpdate then exit;
  PID := StrToIntDef(ExpandConstant('{param:OPCLOOKPID|0}'), 0);
  if PID <= 0 then exit;

  // Wait only for the requesting client. Never terminate it or other OPC sessions.
  Handle := OpenProcess($00100000, False, PID);  // SYNCHRONIZE
  if Handle = 0 then begin
    if DLLGetLastError <> 87 then  // ERROR_INVALID_PARAMETER: process already gone
      Result := CustomMessage('CloseClient');
    exit;
  end;
  try
    if WaitForSingleObject(Handle, 15000) <> 0 then
      Result := CustomMessage('CloseClient');
  finally
    CloseHandle(Handle);
  end;
end;

// Inno replaces the uninstall key on each successful install. Capture ownership
// before that happens, and never infer it from files in a new destination.
procedure ReadInstalledState;
var
  OldDir: String;
begin
  if not RegQueryStringValue(HKA, UninstallKey, 'Inno Setup: App Path', OldDir) or
     not SameText(OldDir, ExpandConstant('{app}')) then exit;
  if not RegQueryStringValue(HKA, UninstallKey, 'Inno Setup: Selected Components', OldComponents) then
    OldComponents := 'main,cli,nethelper,docs';  // 0.3.1 and earlier
  RegQueryStringValue(HKA, UninstallKey, 'Inno Setup: Selected Tasks', OldTasks);
  StringChangeEx(OldComponents, ' ', '', True);
  StringChangeEx(OldTasks, ' ', '', True);
  RegQueryStringValue(HKA, UninstallKey, PathMarker, PathState);
end;

// RegQueryStringValue reads the raw string but does not report its registry type.
function RegGetValue(Root: Integer; Key, Name: String; Flags: Cardinal;
  var Kind: Cardinal; Data, Size: Integer): Integer;
  external 'RegGetValueW@advapi32.dll stdcall';

function UpdatePath(Wanted: Boolean): Boolean;
var
  Root, Status, First, Last: Integer;
  Key, Dir, Paths, Entry: String;
  Kind: Cardinal;
  Found: Boolean;
  Shell: Variant;
  HaveShell: Boolean;
begin
  Result := True;
  if not Wanted and (PathState = '') then exit;
  Result := False;
  Dir := ExpandConstant('{app}');
  if Pos(';', Dir) <> 0 then exit;
  if IsAdminInstallMode then begin
    Root := HKLM;
    Key := 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment';
  end else begin
    Root := HKCU;
    Key := 'Environment';
  end;
  Status := RegGetValue(Root, Key, 'Path', $1000FFFF, Kind, 0, 0); // RRF_NOEXPAND | RRF_RT_ANY
  if Status = 2 then begin
    Kind := 2;  // new PATH uses REG_EXPAND_SZ
    Paths := '';
  end else if (Status <> 0) or ((Kind <> 1) and (Kind <> 2)) or
              not RegQueryStringValue(Root, Key, 'Path', Paths) then exit;

  First := 1;
  Found := False;
  HaveShell := False;
  while First <= Length(Paths) do begin
    Last := First;
    while (Last <= Length(Paths)) and (Paths[Last] <> ';') do Inc(Last);
    Entry := Copy(Paths, First, Last - First);
    // Compare normalized paths on insertion. Remove only the exact text we added.
    if Wanted then begin
      if (Kind = 2) and (Pos('%', Entry) > 0) then begin
        try
          if not HaveShell then begin
            Shell := CreateOleObject('WScript.Shell');
            HaveShell := True;
          end;
          Entry := Shell.ExpandEnvironmentStrings(Entry);
        except
          exit;
        end;
      end;
      Found := SameText(RemoveBackslashUnlessRoot(RemoveQuotes(Trim(Entry))), Dir);
    end else Found := Entry = Dir;
    if Found then break;
    First := Last + 1;
  end;

  if Wanted = Found then begin
    Result := True;
    // Keep an existing marker across updates. A pre-existing user entry has none.
    if Wanted and (PathState <> '') then
      Result := RegWriteStringValue(HKA, UninstallKey, PathMarker, PathState);
    exit;
  end;
  if Wanted then begin
    PathState := 'existing';
    if Status = 2 then PathState := 'absent'
    else if Paths <> '' then begin
      if Paths[Length(Paths)] = ';' then PathState := 'trailing'
      else Paths := Paths + ';';
    end;
    Paths := Paths + Dir;
    if not RegWriteStringValue(HKA, UninstallKey, PathMarker, PathState) then exit;
  end else begin
    if Last <= Length(Paths) then Inc(Last)
    else if (First > 1) and (PathState <> 'trailing') then Dec(First);
    Delete(Paths, First, Last - First);
    if (Paths = '') and (PathState = 'absent') then begin
      Result := RegDeleteValue(Root, Key, 'Path');
      exit;
    end;
  end;
  if Kind = 1 then Result := RegWriteStringValue(Root, Key, 'Path', Paths)
  else Result := RegWriteExpandStringValue(Root, Key, 'Path', Paths);
  if Wanted and not Result then RegDeleteValue(HKA, UninstallKey, PathMarker);
end;

function Deselected(const Component: String): Boolean;
begin
  Result := (Pos(',' + Component + ',', ',' + OldComponents + ',') > 0) and
            not WizardIsComponentSelected(Component);
end;

procedure RemoveOwnedFile(const Filename: String);
begin
  if FileExists(Filename) and not DeleteFile(Filename) then
    SuppressibleMsgBox(FmtMessage(CustomMessage('RemoveError'), [Filename]), mbError, MB_OK, IDOK);
end;

procedure RemoveDeselected;
var
  Base, Link: String;
  Shell, Shortcut: Variant;
begin
  Base := ExpandConstant('{app}\');
  if Deselected('cli') then RemoveOwnedFile(Base + 'opclook-cli.exe');
  if Deselected('nethelper') then begin
    RemoveOwnedFile(Base + 'opclook-nethelper.exe');
    RemoveOwnedFile(Base + 'nethelper.manifest');
  end;
  if Deselected('docs') then begin
    RemoveOwnedFile(Base + 'README.md');
    // Exact paths from the staged package, never a recursive deletion.
#include DocCleanup
  end;
  if (Pos(',desktopicon,', ',' + OldTasks + ',') > 0) and not WizardIsTaskSelected('desktopicon') then begin
    Link := ExpandConstant('{autodesktop}\{#Product}.lnk');
    if FileExists(Link) then begin
      try
        Shell := CreateOleObject('WScript.Shell');
        Shortcut := Shell.CreateShortcut(Link);
        if SameText(Shortcut.TargetPath, Base + '{#Client}') then RemoveOwnedFile(Link);
      except
        SuppressibleMsgBox(GetExceptionMessage, mbError, MB_OK, IDOK);
      end;
    end;
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssInstall then ReadInstalledState;
  if CurStep = ssPostInstall then begin
    if not UpdatePath(WizardIsComponentSelected('cli') and WizardIsTaskSelected('addtopath')) then
      SuppressibleMsgBox(CustomMessage('PathError'), mbError, MB_OK, IDOK);
    RemoveDeselected;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then begin
    ReadInstalledState;
    if not UpdatePath(False) then
      SuppressibleMsgBox(CustomMessage('PathError'), mbError, MB_OK, IDOK);
  end;
end;
