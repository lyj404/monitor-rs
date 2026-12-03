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
SetupIconFile={#PackageDir}\monitor-rs.ico
UninstallDisplayIcon={app}\monitor-rs.ico
LanguageDetectionMethod=uilanguage
ShowLanguageDialog=no
UsePreviousLanguage=no

[Languages]
; Inno Setup falls back to the first entry when the display language has no match.
Name: "english"; MessagesFile: "compiler:Default.isl"
; Chinese message files are from https://jrsoftware.org/inno-setup/translations
Name: "chinesesimplified"; MessagesFile: "languages\ChineseSimplified.isl"
Name: "chinesetraditional"; MessagesFile: "languages\ChineseTraditional.isl"

[Files]
Source: "{#PackageDir}\*"; DestDir: "{app}"

[Icons]
Name: "{autoprograms}\monitor-rs"; Filename: "{app}\monitor-rs.exe"; WorkingDir: "{app}"; IconFilename: "{app}\monitor-rs.ico"
