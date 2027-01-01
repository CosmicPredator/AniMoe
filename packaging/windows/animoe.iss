; Inno Setup script for AniMoe.
; Build with: ISCC.exe animoe.iss /DAppVersion=0.1.2 /DArch=x64 /DSourceExe=<path> /DOutputDir=<dir>

#ifndef AppVersion
  #define AppVersion "0.1.2"
#endif
#ifndef Arch
  #define Arch "x64"
#endif
#ifndef SourceExe
  #define SourceExe "..\..\target\release\animoe.exe"
#endif
#ifndef OutputDir
  #define OutputDir "..\..\dist"
#endif
#ifndef IconFile
  #define IconFile "..\..\assets\icon\dev.animoe.ico"
#endif
#ifndef LicenseFile
  #define LicenseFile "..\..\LICENSE"
#endif

[Setup]
AppId={{7D6F0C3A-4E0B-4A5E-9B5F-5B6C1D4E2A11}
AppName=AniMoe
AppVersion={#AppVersion}
AppVerName=AniMoe {#AppVersion}
AppPublisher=Cosmic Predator
AppPublisherURL=https://github.com/CosmicPredator/AniMoe
AppSupportURL=https://github.com/CosmicPredator/AniMoe/issues
AppUpdatesURL=https://github.com/CosmicPredator/AniMoe/releases
DefaultDirName={autopf}\AniMoe
DefaultGroupName=AniMoe
DisableProgramGroupPage=yes
LicenseFile={#LicenseFile}
OutputDir={#OutputDir}
OutputBaseFilename=AniMoe-{#AppVersion}-windows-{#Arch}-setup
SetupIconFile={#IconFile}
WizardImageFile=..\..\assets\icon\installer-large.bmp
WizardSmallImageFile=..\..\assets\icon\installer-small.bmp
WizardImageStretch=no
UninstallDisplayIcon={app}\dev.animoe.ico
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
#if Arch == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#else
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#endif

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#IconFile}"; DestDir: "{app}"; DestName: "dev.animoe.ico"; Flags: ignoreversion
Source: "{#LicenseFile}"; DestDir: "{app}"; DestName: "LICENSE"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\AniMoe"; Filename: "{app}\animoe.exe"; IconFilename: "{app}\dev.animoe.ico"
Name: "{autodesktop}\AniMoe"; Filename: "{app}\animoe.exe"; Tasks: desktopicon; IconFilename: "{app}\dev.animoe.ico"

[Run]
Filename: "{app}\animoe.exe"; Description: "{cm:LaunchProgram,AniMoe}"; Flags: nowait postinstall skipifsilent
