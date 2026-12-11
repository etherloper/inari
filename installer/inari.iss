; Windows installer for Inari, built with Inno Setup 6.3 or later.
; scripts/release.ps1 compiles it and passes the version:
;   ISCC.exe /DAppVersion=0.1.0 installer\inari.iss

#ifndef AppVersion
  #error Pass the version: ISCC /DAppVersion=x.y.z installer\inari.iss
#endif

#define AppName "Inari"
#define AppExe "inari.exe"
#define AppUrl "https://github.com/etherloper/inari"
#define Root AddBackslash(SourcePath) + ".."

[Setup]
; The AppId identifies Inari across versions so upgrades replace it in place.
; Never change it.
AppId={{2E752B8B-516A-465A-97EE-6AF035DCF21A}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=etherloper
AppPublisherURL={#AppUrl}
AppSupportURL={#AppUrl}/issues
AppUpdatesURL={#AppUrl}/releases
AppComments=The modern video player
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
; Installs for all users by default, or just the current user without admin
; rights if they pick that in the first dialog.
PrivilegesRequired=admin
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
LicenseFile={#Root}\LICENSE
SetupIconFile={#Root}\assets\icon\inari.ico
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
WizardStyle=modern
OutputDir={#Root}\dist
OutputBaseFilename=inari-{#AppVersion}-windows-x64-setup
Compression=lzma2/max
SolidCompression=yes
; Lets the installer close a running Inari before replacing it.
CloseApplications=yes
ChangesAssociations=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "openwith"; Description: "Add Inari to ""Open with"" for video files"; GroupDescription: "File types:"

[Files]
Source: "{#Root}\target\release\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Root}\vendor\mpv\libmpv-2.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Root}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Registry]
; A ProgID for videos opened with Inari. Listing it under each extension's
; OpenWithProgids offers Inari in "Open with" without taking over the
; user's default player; they can still choose Inari as the default there.
Root: HKA; Subkey: "Software\Classes\Inari.Video"; ValueType: string; ValueData: "Video (Inari)"; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Inari.Video\DefaultIcon"; ValueType: string; ValueData: """{app}\{#AppExe}"",0"; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Inari.Video\shell\open\command"; ValueType: string; ValueData: """{app}\{#AppExe}"" ""%1"""; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\{#AppExe}"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "{#AppName}"; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\{#AppExe}\shell\open\command"; ValueType: string; ValueData: """{app}\{#AppExe}"" ""%1"""; Tasks: openwith
#define VideoExt(Ext) \
  'Root: HKA; Subkey: "Software\Classes\' + Ext + '\OpenWithProgids"; ValueType: string; ValueName: "Inari.Video"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith' + NewLine + \
  'Root: HKA; Subkey: "Software\Classes\Applications\' + AppExe + '\SupportedTypes"; ValueType: string; ValueName: "' + Ext + '"; ValueData: ""; Tasks: openwith' + NewLine
{#VideoExt(".mkv")}
{#VideoExt(".mp4")}
{#VideoExt(".m4v")}
{#VideoExt(".mov")}
{#VideoExt(".avi")}
{#VideoExt(".webm")}
{#VideoExt(".wmv")}
{#VideoExt(".flv")}
{#VideoExt(".ts")}
{#VideoExt(".m2ts")}
{#VideoExt(".mpg")}
{#VideoExt(".mpeg")}
{#VideoExt(".ogv")}
{#VideoExt(".3gp")}
; Playlists and live-stream (HLS) playlists.
{#VideoExt(".m3u")}
{#VideoExt(".m3u8")}

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent
; Inari's own updater runs this installer silently with /update=1 after
; quitting; start the new version again once it's in place.
; runasoriginaluser: as the user, not as the admin the install may run as.
Filename: "{app}\{#AppExe}"; Flags: nowait runasoriginaluser; Check: IsUpdating

[Code]
function IsUpdating: Boolean;
begin
  Result := ExpandConstant('{param:update|0}') = '1';
end;
