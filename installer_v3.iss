[Setup]
AppId={{8F4C7B2A-9D3E-4E12-A8B5-3C6F0D1E9A44}
AppName=AURAForge Gamepad Suite v3.0
AppVersion=3.0.0
AppPublisher=AURAForge Engineering
DefaultDirName={autopf}\AURAForge Gamepad Suite
DefaultGroupName=AURAForge Gamepad Suite
DisableProgramGroupPage=yes
OutputDir=installer_output
OutputBaseFilename=AURAForge_v3_0_Setup
Compression=lzma2/ultra64
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
UninstallDisplayIcon={app}\auraforge-app.exe
AppMutex=Local\AURAForge_SingleInstance_v3
CloseApplications=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Additional icons:"; Flags: unchecked
Name: "trayautostart"; Description: "Start AURAForge in zero-VRAM tray mode on Windows login"; GroupDescription: "Startup:"; Flags: unchecked

[Files]
Source: "rust\target\release\auraforge-app.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "rust\target\release\auraforge-cli.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "drivers\*"; DestDir: "{app}\drivers"; Flags: ignoreversion recursesubdirs createallsubdirs skipifsourcedoesntexist
Source: "assets\*"; DestDir: "{app}\assets"; Flags: ignoreversion recursesubdirs createallsubdirs skipifsourcedoesntexist

[Icons]
Name: "{group}\AURAForge Gamepad Suite"; Filename: "{app}\auraforge-app.exe"
Name: "{group}\Uninstall AURAForge"; Filename: "{uninstallexe}"
Name: "{autodesktop}\AURAForge Gamepad Suite"; Filename: "{app}\auraforge-app.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "AURAForgeTray"; ValueData: """{app}\auraforge-app.exe"" --tray"; Tasks: trayautostart; Flags: uninsdeletevalue

[Run]
Filename: "{app}\auraforge-app.exe"; Description: "Launch AURAForge Gamepad Suite"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{app}\auraforge-cli.exe"; Parameters: "--uncloak-all"; Flags: runhidden; RunOnceId: "UncloakHidHide"