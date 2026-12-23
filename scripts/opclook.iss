; ISCC receives PackageDir, OutputDirPath, OutputName and AppVersion from the
; release build. Install only the staged package, never the Cargo output tree.
#define Product "OPCLook"
#define Client "opclook.exe"

[Setup]
AppId={#Product}
AppName={#Product}
AppVersion={#AppVersion}
AppPublisher=OPCLook contributors
AppPublisherURL=https://github.com/boogy777-lgtm/OPCLook
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
; Keep an update in the original scope (including per-user installs from 0.3.0).
UsePreviousPrivileges=yes
DefaultDirName={autopf}\{#Product}
DisableProgramGroupPage=yes
RestartApplications=no
WizardStyle=modern
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\{#Client}
OutputDir={#OutputDirPath}
OutputBaseFilename={#OutputName}
Compression=lzma2
SolidCompression=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
; Only tracked package files are removed on uninstall. Settings and PKI stay in AppData.
Source: "{#PackageDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{autoprograms}\{#Product}"; Filename: "{app}\{#Client}"; WorkingDir: "{app}"
Name: "{autodesktop}\{#Product}"; Filename: "{app}\{#Client}"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#Client}"; Description: "{cm:LaunchProgram,{#Product}}"; WorkingDir: "{app}"; Flags: postinstall nowait skipifsilent runasoriginaluser
