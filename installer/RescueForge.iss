#ifndef AppVersion
  #define AppVersion "1.0.0"
#endif

[Setup]
AppId={{C5244C1F-B8DD-4333-A0F2-C0CFC9B48102}
AppName=RescueForge
AppVersion={#AppVersion}
AppPublisher=TitouanRoger
AppPublisherURL=https://github.com/TitouanRoger/RescueForge
AppSupportURL=https://github.com/TitouanRoger/RescueForge/issues
DefaultDirName={autopf}\RescueForge
DefaultGroupName=RescueForge
DisableProgramGroupPage=yes
OutputDir=..\dist
OutputBaseFilename=RescueForge-Setup
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\RescueForge.exe
LicenseFile=..\LICENSE
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes

[Languages]
Name: "french"; MessagesFile: "compiler:Languages\French.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "german"; MessagesFile: "compiler:Languages\German.isl"
Name: "italian"; MessagesFile: "compiler:Languages\Italian.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\dist\RescueForge.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\RescueForge"; Filename: "{app}\RescueForge.exe"
Name: "{autodesktop}\RescueForge"; Filename: "{app}\RescueForge.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\RescueForge.exe"; Description: "{cm:LaunchProgram,RescueForge}"; Flags: nowait postinstall skipifsilent shellexec

[UninstallDelete]
Type: files; Name: "{app}\RescueForge.exe.old"
Type: files; Name: "{app}\RescueForge.exe.new"
