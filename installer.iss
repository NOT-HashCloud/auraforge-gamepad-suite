; Inno Setup 6 Script for AURAForge Gamepad Suite (Stage 5 Final Packaging)
[Setup]
AppId={{8D6E4E9A-7A42-4B3C-9D81-2A7F91C4E5B0}
AppName=AURAForge Gamepad Suite
AppVersion=2.1.0
AppPublisher=AURAForge Engineering
DefaultDirName={autopf}\AURAForge Gamepad Suite
DefaultGroupName=AURAForge Gamepad Suite
OutputDir=installer_out
OutputBaseFilename=AURAForge_Setup
SetupIconFile=assets\auraforge.ico
UninstallDisplayIcon={app}\AURAForge.exe
Compression=lzma2/fast
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible

[Files]
Source: "dist\AURAForge\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\AURAForge Gamepad Suite"; Filename: "{app}\AURAForge.exe"
Name: "{autodesktop}\AURAForge Gamepad Suite"; Filename: "{app}\AURAForge.exe"

[Run]
Filename: "{app}\AURAForge.exe"; Description: "Launch AURAForge Gamepad Suite"; Flags: nowait postinstall skipifsilent