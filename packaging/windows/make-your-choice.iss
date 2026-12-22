; Windows installer for Make Your Choice (Inno Setup 7).
;
; Build:  iscc packaging\windows\make-your-choice.iss
;         (after `cargo build --release -p myc-app`; the installer lands in dist\)
;         The version comes from the exe, which gets it from Cargo.toml.
;
; The same installer updates an existing install: the app downloads it from the release in the
; background, checks its SHA-256 and keeps it next to the exe until the user restarts or quits the
; app. Then it runs it with /VERYSILENT, and the [Run] entry starts the new version. The app adds
; /NOLAUNCH=1 when it installs as the user quits (nothing starts afterwards), and /AUTOSTART=1 when
; it installs as it starts with Windows (the new version starts in the tray).

#ifndef SourceExe
  #define SourceExe "..\..\target\release\make-your-choice.exe"
#endif
#ifndef Version
  #define Version GetStringFileInfo(SourceExe, "ProductVersion")
#endif
#if Version == ""
  #error The exe has no version. Build it with cargo first.
#endif
#ifndef OutputDir
  #define OutputDir "..\..\dist"
#endif

; Windows version resources take four numbers, so a pre-release suffix (-beta.1) is cut off.
#define Dash Pos("-", Version)
#if Dash > 0
  #define NumericVersion Copy(Version, 1, Dash - 1)
#else
  #define NumericVersion Version
#endif

#define AppName "Make Your Choice"
#define AppExe "make-your-choice.exe"
#define RepoUrl "https://github.com/crweul/make-your-choice"

[Setup]
; Never change the AppId: it is how an update finds the existing install.
AppId={{B0A87885-3751-419D-825E-C7E0FD4CF86D}
AppName={#AppName}
AppVersion={#Version}
AppVerName={#AppName} {#Version}
AppPublisher=Kaii
AppPublisherURL={#RepoUrl}
AppSupportURL={#RepoUrl}/issues
AppUpdatesURL={#RepoUrl}/releases
AppCopyright=GPL-3.0-or-later
VersionInfoVersion={#NumericVersion}
VersionInfoProductName={#AppName}
VersionInfoDescription={#AppName} installer
DefaultDirName={autopf}\{#AppName}
DisableProgramGroupPage=yes
DisableReadyPage=yes
; The app changes the hosts file and the firewall, so it always runs as administrator anyway.
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir={#OutputDir}
OutputBaseFilename=MakeYourChoice-Windows-x64-Setup
SetupIconFile=..\..\assets\icon.ico
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
WizardStyle=modern
Compression=lzma2/ultra64
SolidCompression=yes
; Close a running copy. The app quits when the Restart Manager asks; "force" ends it anyway if
; it doesn't, so an update never stalls.
CloseApplications=force
RestartApplications=no
ShowLanguageDialog=auto

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "de"; MessagesFile: "compiler:Languages\German.isl"
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"
Name: "es"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "it"; MessagesFile: "compiler:Languages\Italian.isl"
Name: "pt"; MessagesFile: "compiler:Languages\Portuguese.isl"
Name: "ptbr"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"
Name: "nl"; MessagesFile: "compiler:Languages\Dutch.isl"
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"
Name: "uk"; MessagesFile: "compiler:Languages\Ukrainian.isl"
Name: "bg"; MessagesFile: "compiler:Languages\Bulgarian.isl"
Name: "pl"; MessagesFile: "compiler:Languages\Polish.isl"
Name: "ja"; MessagesFile: "compiler:Languages\Japanese.isl"
Name: "zh"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; DestName: "{#AppExe}"; Flags: ignoreversion

[Icons]
; The AppUserModelID lets Windows show the app's notifications under its own name and icon.
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"; AppUserModelID: "crweul.MakeYourChoice"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Run]
; Runs after an interactive install (as a ticked checkbox) and after a silent update.
; runascurrentuser: postinstall entries otherwise start as the non-elevated original user, and
; Windows refuses to start the app (it requires administrator rights) that way: error 740.
; Setup is already elevated, so this starts it without a second prompt.
Filename: "{app}\{#AppExe}"; Parameters: "{code:LaunchParams}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall runascurrentuser; Check: ShouldLaunch

[UninstallRun]
; Close the app, then take the region lock off and remove the autostart task, so uninstalling
; never leaves the game blocked from regions.
Filename: "{sys}\taskkill.exe"; Parameters: "/F /IM {#AppExe}"; Flags: runhidden; RunOnceId: "StopApp"
Filename: "{app}\{#AppExe}"; Parameters: "uninstall-cleanup"; Flags: runhidden waituntilterminated; RunOnceId: "Cleanup"

[UninstallDelete]
; Downloaded updates (update-<version>-setup.exe and the files kept with it), and 3.0.0's.
Type: files; Name: "{app}\update-*"

[Code]
// /NOLAUNCH=1: the app installed an update as the user quit it; don't start it again.
function ShouldLaunch: Boolean;
begin
  Result := ExpandConstant('{param:NOLAUNCH|0}') <> '1';
end;

// /AUTOSTART=1: the app installed an update as it started with Windows; start it in the tray.
function LaunchParams(Param: String): String;
begin
  if ExpandConstant('{param:AUTOSTART|0}') = '1' then
    Result := '--autostart'
  else
    Result := '';
end;
