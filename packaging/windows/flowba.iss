; Flowba installer for Windows (Inno Setup 6).
;
; Per-user install: no admin rights, goes to %LOCALAPPDATA%\Programs\Flowba.
; It does not touch Claude Code's settings: the app connects itself when the
; user clicks "Conectar". Uninstalling removes Flowba's hooks from
; ~/.claude/settings.json (leaving everything else) but keeps the history
; database in %USERPROFILE%\.flowba (before 0.0.1-beta.5 it was in
; %LOCALAPPDATA%\Flowba; the app moves it once and keeps the old folder).
;
; Built by .github/workflows/release.yml:
;   iscc /DAppVersion=0.0.1-beta.1 /DSourceDir=target\release /DOutputDir=dist packaging\windows\flowba.iss

#ifndef AppVersion
  #error Pass /DAppVersion=X.Y.Z
#endif
#ifndef SourceDir
  #define SourceDir "..\..\target\release"
#endif
#ifndef OutputDir
  #define OutputDir "..\..\dist"
#endif

[Setup]
AppId={{7B0F3C2E-5A51-4C4B-9E0B-F10BA0F10BA1}
AppName=Flowba
AppVersion={#AppVersion}
AppVerName=Flowba {#AppVersion}
AppPublisher=Flowba
AppPublisherURL=https://github.com/baiest/flowba
AppSupportURL=https://github.com/baiest/flowba/issues
DefaultDirName={localappdata}\Programs\Flowba
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutputDir}
OutputBaseFilename=Flowba-{#AppVersion}-windows-x64-setup
SetupIconFile=..\..\assets\icons\flowba.ico
UninstallDisplayIcon={app}\flowba.exe
UninstallDisplayName=Flowba
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes

[Languages]
Name: "es"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceDir}\flowba.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\flowba-hook.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\Flowba"; Filename: "{app}\flowba.exe"
Name: "{userdesktop}\Flowba"; Filename: "{app}\flowba.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\flowba.exe"; Description: "{cm:LaunchProgram,Flowba}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
; Remove Flowba's hooks from Claude Code (backs settings.json up first).
Filename: "{app}\flowba-hook.exe"; Parameters: "uninstall"; Flags: runhidden waituntilterminated; RunOnceId: "RemoveClaudeHooks"
