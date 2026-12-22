; Aiden's Windows installer: a per-user Inno Setup 6 wizard, like VS Code's
; User Setup (no administrator rights). Built by tools/build/package-aiden-setup.sh
; from a portable package's aiden\ folder (aiden.exe, the GUI-subsystem app;
; aiden.com, the console launcher a typed `aiden` runs; conpty.dll and
; OpenConsole.exe, the ConPTY Aiden's panes run on; LICENSE and
; THIRD-PARTY-NOTICES.txt, which [Files] installs beside them like the rest):
;
;   iscc /DAppVersion=0.1.0 /DArch=x64|arm64 /DSource=<dir with aiden.exe>
;        /DOutputDir=<dir> /DOutputName=<file name without .exe> aiden-setup.iss
;
; It installs into %LOCALAPPDATA%\Programs\Aiden, adds a Start menu shortcut
; carrying Aiden's AppUserModelID (the taskbar groups its windows under it,
; toasts name it), optionally a desktop shortcut and the folder on the user's
; PATH (the aiden command: `aiden open`, scripting), when the user checks it
; (unchecked by default: Aiden never registers unasked; Settings > General >
; System changes it later) registers Aiden's folder action and file types
; with Explorer (`aiden register`), and an Add/Remove Programs entry whose
; uninstaller undoes all of it. Aiden then updates itself in that folder
; (app/aiden/src/update.rs); installing over a running Aiden renames the
; running executables and ConPTY aside the way the updater does, so
; the session daemon (holding conpty.dll, running OpenConsole.exe per pane)
; keeps every program alive.

#ifndef AppVersion
  #error Pass /DAppVersion=...
#endif
#ifndef Arch
  #error Pass /DArch=x64 or /DArch=arm64
#endif
#ifndef Source
  #error Pass /DSource=<the package's aiden folder>
#endif
#ifndef OutputDir
  #define OutputDir "."
#endif
#ifndef OutputName
  #define OutputName "Aiden-" + AppVersion + "-setup"
#endif

[Setup]
AppId={{53844E95-3359-4097-B2A4-2E370342389F}
AppName=Aiden
AppVersion={#AppVersion}
AppVerName=Aiden {#AppVersion}
AppPublisher=Aiden
AppPublisherURL=https://aiden.rbc.com
AppSupportURL=https://aiden.rbc.com
AppUpdatesURL=https://artifactory.rbc.com/artifactory/aiden-release/aiden
DefaultDirName={localappdata}\Programs\Aiden
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
#if Arch == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#else
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#endif
OutputDir={#OutputDir}
OutputBaseFilename={#OutputName}
SetupIconFile={#SourcePath}\..\..\app\aiden\assets\icon\aiden.ico
UninstallDisplayIcon={app}\aiden.exe
UninstallDisplayName=Aiden
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ChangesEnvironment=yes
; Running Terns keep going: their files are renamed aside (PrepareToInstall).
CloseApplications=no
; No RedirectionGuard (Inno Setup 6.7 enables it by default): it rides on the
; process token, so the Aiden "Open Aiden" starts would pass it to its session
; daemon and every shell there, which then can't follow junctions the user
; made (Scoop's apps\<app>\current: "Shim: Could not create process",
; "untrusted mount point", error 448). A per-user install guards nothing
; with it: Setup has no rights the user lacks.
RedirectionGuard=no

[Tasks]
Name: "addtopath"; Description: "Add the aiden command to PATH (new terminals)"
Name: "desktopicon"; Description: "Create a desktop shortcut"; Flags: unchecked
Name: "associate"; Description: "Add ""Open in Aiden"" to folders in Explorer and list Aiden under ""Open with"" for text, code, image and notebook files"; Flags: unchecked

[Files]
Source: "{#Source}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\Aiden"; Filename: "{app}\aiden.exe"; AppUserModelID: "ca.rbc.aidenstudio"
Name: "{autodesktop}\Aiden"; Filename: "{app}\aiden.exe"; AppUserModelID: "ca.rbc.aidenstudio"; Tasks: desktopicon

[Run]
Filename: "{app}\aiden.exe"; Parameters: "register"; Flags: runhidden; Tasks: associate
Filename: "{app}\aiden.exe"; Description: "Open Aiden"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{app}\aiden.exe"; Parameters: "unregister"; Flags: runhidden; RunOnceId: "unregister"

[UninstallDelete]
; What installs and updates set aside (.aiden.exe.old-*, .conpty.dll.old-*,
; …).
Type: filesandordirs; Name: "{app}\.*.old-*"
Type: filesandordirs; Name: "{app}\.*.new-*"

[Code]
const
  EnvKey = 'Environment';

{ The user's PATH entries, split on ';'. }
function PathHas(Dir: String): Boolean;
var
  Path: String;
begin
  if not RegQueryStringValue(HKCU, EnvKey, 'Path', Path) then
    Path := '';
  Result := Pos(';' + Uppercase(Dir) + ';', ';' + Uppercase(Path) + ';') > 0;
end;

{ Appends Dir to the user's PATH unless it is there. }
procedure AddToPath(Dir: String);
var
  Path: String;
begin
  if PathHas(Dir) then
    exit;
  if not RegQueryStringValue(HKCU, EnvKey, 'Path', Path) then
    Path := '';
  if (Path <> '') and (Copy(Path, Length(Path), 1) <> ';') then
    Path := Path + ';';
  RegWriteExpandStringValue(HKCU, EnvKey, 'Path', Path + Dir);
end;

{ Takes Dir out of the user's PATH. }
procedure RemoveFromPath(Dir: String);
var
  Path: String;
  At: Integer;
begin
  if not RegQueryStringValue(HKCU, EnvKey, 'Path', Path) then
    exit;
  Path := ';' + Path + ';';
  At := Pos(';' + Uppercase(Dir) + ';', Uppercase(Path));
  if At = 0 then
    exit;
  Delete(Path, At, Length(Dir) + 1);
  Path := Copy(Path, 2, Length(Path) - 2);
  RegWriteExpandStringValue(HKCU, EnvKey, 'Path', Path);
end;

{ Renames Name in the install folder aside (.<name>.old-<stamp>), as the
  updater does: a running aiden.exe (a window, the session daemon), a
  loaded conpty.dll or a running OpenConsole.exe keeps going from the
  renamed file, and the new one takes its place. }
procedure SetAside(Name, Stamp: String);
var
  Existing: String;
begin
  Existing := ExpandConstant('{app}\') + Name;
  if FileExists(Existing) or DirExists(Existing) then
    RenameFile(Existing, ExpandConstant('{app}\.') + Name + '.old-' + Stamp);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Stamp: String;
begin
  Stamp := GetDateTimeString('yyyymmddhhnnss', #0, #0);
  SetAside('aiden.exe', Stamp);
  SetAside('aiden.com', Stamp);
  SetAside('conpty.dll', Stamp);
  SetAside('OpenConsole.exe', Stamp);
  Result := '';
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('addtopath') then
    AddToPath(ExpandConstant('{app}'));
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    RemoveFromPath(ExpandConstant('{app}'));
end;
