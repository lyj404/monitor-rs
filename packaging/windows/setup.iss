[Setup]
AppId=monitor-rs
AppName=monitor-rs
AppVersion={#AppVersion}
AppPublisher=monitor-rs contributors
AppPublisherURL=https://github.com/lyj404/monitor-rs
DefaultDirName={autopf}\monitor-rs
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
MinVersion=10.0
PrivilegesRequired=admin
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
UninstallDisplayIcon={app}\monitor-rs.exe

[Files]
Source: "{#PackageDir}\*"; DestDir: "{app}"

[Icons]
Name: "{autoprograms}\monitor-rs"; Filename: "{app}\monitor-rs.exe"; WorkingDir: "{app}"
