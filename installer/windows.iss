; CUK-CUK MODBUS installer for Windows, built with Inno Setup 6:
;   cargo build --release
;   ISCC.exe installer\windows.iss
; The result is target\installer\CUK-CUK-MODBUS-<version>-setup.exe

#define Name "CUK-CUK MODBUS"
#define Exe "cuk-cuk-modbus.exe"
#define Version "0.1.1"

[Setup]
AppId={{6E0B7C52-3F0A-4B7E-9C55-2D7A3B1F4C08}
AppName={#Name}
AppVersion={#Version}
AppVerName={#Name} {#Version}
AppPublisher=Auzzii
AppContact=atis@casno.lv
; For the current user only: no administrator password, and the "lang" folder stays writable.
PrivilegesRequired=lowest
DefaultDirName={autopf}\{#Name}
DisableProgramGroupPage=yes
DisableDirPage=auto
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
SetupIconFile=..\assets\logo\icon.ico
UninstallDisplayIcon={app}\{#Exe}
UninstallDisplayName={#Name}
OutputDir=..\target\installer
OutputBaseFilename=CUK-CUK-MODBUS-{#Version}-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "de"; MessagesFile: "compiler:Languages\German.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "..\target\release\{#Exe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\profiles\*.json"; DestDir: "{app}\profiles"; Flags: ignoreversion
Source: "..\LICENSE-CODE.txt"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "..\SMALL-BUSINESS-PERMISSION.md"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "..\NOTICE.txt"; DestDir: "{app}\licenses"; Flags: ignoreversion
Source: "..\THIRD-PARTY-LICENSES.txt"; DestDir: "{app}\licenses"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#Name}"; Filename: "{app}\{#Exe}"; WorkingDir: "{userdocs}"
Name: "{autodesktop}\{#Name}"; Filename: "{app}\{#Exe}"; WorkingDir: "{userdocs}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#Exe}"; Description: "{cm:LaunchProgram,{#Name}}"; WorkingDir: "{userdocs}"; Flags: nowait postinstall skipifsilent
