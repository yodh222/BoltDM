; BoltDM Windows installer (Inno Setup 6)
; Build after `cargo build --release` with:
;   iscc installer\BoltDM.iss

#define AppName "BoltDM"
#define AppVersion "0.2.0"
#define AppPublisher "Yodh222"
#define AppExeName "boltdm-gui.exe"

[Setup]
AppId={{B8D8FD8D-539E-452F-BD95-7CDB1551DB37}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher={#AppPublisher}
DefaultDirName={autopf}\BoltDM
DefaultGroupName=BoltDM
DisableProgramGroupPage=yes
OutputDir=..\dist
OutputBaseFilename=BoltDM-Setup-{#AppVersion}-x64
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
UninstallDisplayIcon={app}\{#AppExeName}

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional shortcuts:"; Flags: unchecked

[Files]
Source: "..\target\release\{#AppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\extensions\chromium\*"; DestDir: "{app}\browser-extension"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\BoltDM"; Filename: "{app}\{#AppExeName}"
Name: "{autodesktop}\BoltDM"; Filename: "{app}\{#AppExeName}"; Tasks: desktopicon
Name: "{autoprograms}\BoltDM Browser Extension"; Filename: "{app}\browser-extension\README.md"

[Run]
Filename: "{app}\{#AppExeName}"; Description: "Launch BoltDM"; Flags: nowait postinstall skipifsilent
