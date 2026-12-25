; PdxNext-Rust Inno Setup installer.
;
; Built by `cargo xtask package` (xtask/src/package.rs). The package task reads
; the version from the root Cargo.toml (single source), compiles the release
; binary through the shared xtask build lock, then invokes ISCC with an
; include file that defines AppVersion / RepoRoot / Payload / OutputDir.
;
; Direct compile:
;   ISCC /DAppVersion=0.1.2 /DRepoRoot=../.. installer/inno/PdxNext.iss
;
; Privileges: the installer always runs as the invoking user. It never asks
; for administrator rights by default and keeps files, shortcuts and the
; uninstall entry in the per-user locations. A global install only happens
; when the user explicitly passes /ALLUSERS (or runs Setup from an already
; elevated shell); there is no automatic scope dialog and no silent elevation.
; Choosing an unwritable directory reports the problem and asks for another
; folder instead of elevating. Interactive installs show the message and stay on
; the directory page; silent installs (the updater) exit with an error instead of
; guessing another folder.
;
; Legacy protection: the old WinUI product lives in a folder named PdxNext
; (PdxLauncher.App.exe / unins000.exe) with its own AppId and uninstall entry.
; This installer has a separate AppId, defaults to the independent
; PdxNext-Rust folder and refuses to install into a WinUI folder.
;
; The previous self-contained Rust setup under installer/ is kept as a legacy
; fallback and is not built by the default packaging flow.

#ifndef AppVersion
  #error AppVersion must be supplied from the root Cargo.toml (cargo xtask package)
#endif
#ifndef RepoRoot
  #define RepoRoot "..\.."
#endif
#ifndef Payload
  #define Payload RepoRoot + "\target\release\pdxnext-rust.exe"
#endif
#ifndef McpPayload
  #define McpPayload RepoRoot + "\target\release\pdxnext-mcp.exe"
#endif
#ifndef OutputDir
  #define OutputDir RepoRoot + "\dist\installer"
#endif

; Optional test-only compilation (never used by packaging): points the same
; installer script at a temporary AppId, default directory and registry-free
; uninstall recording so lifecycle checks cannot touch real HKCU or shortcuts.
; IsolatedAppGuid and IsolatedDefaultDir must be supplied with /D by the test.
#ifdef IsolatedVerify
#ifndef IsolatedAppGuid
  #error IsolatedAppGuid must be supplied with IsolatedVerify
#endif
#ifndef IsolatedDefaultDir
  #error IsolatedDefaultDir must be supplied with IsolatedVerify
#endif
#define IsolatedAppId "{{" + IsolatedAppGuid + "}"
#endif

#define AppName "PdxNext-Rust"
#define AppExeName "pdxnext-rust.exe"
; Matches SetCurrentProcessExplicitAppUserModelID("PdxNext.Launcher") in src/main.rs.
#define AppUserModelId "PdxNext.Launcher"

[Setup]
; Stable AppId keeps Inno upgrades and removals on the same uninstall entry.
#ifdef IsolatedVerify
AppId={#IsolatedAppId}
DefaultDirName={#IsolatedDefaultDir}
CreateUninstallRegKey=no
UpdateUninstallLogAppName=no
#else
AppId={{8F3C2A54-7B1D-4C0E-9A5E-2D6F0B7C1A93}
DefaultDirName={autopf}\PdxNext-Rust
#endif
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=PdxNext
VersionInfoVersion={#AppVersion}
VersionInfoProductName={#AppName}
VersionInfoProductTextVersion={#AppVersion}
VersionInfoDescription={#AppName} Setup
DisableProgramGroupPage=yes
UsePreviousAppDir=yes
; Inno's default `auto` hides the directory page once a previous install is
; detected, so an upgrade could never move to another folder. Keep it visible;
; UsePreviousAppDir still prefills the previous directory.
DisableDirPage=no
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=commandline
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
OutputDir={#OutputDir}
OutputBaseFilename=PdxNext-Setup-{#AppVersion}
SetupIconFile={#RepoRoot}\src\assets\pdxnext.ico
UninstallDisplayName={#AppName}
UninstallDisplayIcon={app}\{#AppExeName}
Compression=lzma2/max
SolidCompression=yes
LZMANumBlockThreads=1
WizardStyle=modern
CloseApplications=yes
RestartApplications=no
DisableReadyPage=no

; Signing hook: `cargo xtask package` passes /DSignToolName=<name> together with
; /S<name>=<command> when PDXNEXT_SIGNTOOL and PDXNEXT_SIGN_COMMAND are set.
; No certificate is bundled and no signing is required to compile.
#ifdef SignToolName
SignTool={#SignToolName}
SignedUninstaller=yes
#endif

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "chinesesimplified"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
#ifdef SdkBundle
Source: "{#SdkBundle}\release-files.json"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SdkBundle}\runtime\*"; DestDir: "{app}\runtime"; Flags: ignoreversion recursesubdirs createallsubdirs
#endif
Source: "{#Payload}"; DestDir: "{app}"; DestName: "{#AppExeName}"; Flags: ignoreversion
Source: "{#McpPayload}"; DestDir: "{app}"; DestName: "pdxnext-mcp.exe"; Flags: ignoreversion

#ifndef IsolatedVerify
[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExeName}"; IconFilename: "{app}\{#AppExeName}"; IconIndex: 0; AppUserModelID: "{#AppUserModelId}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; IconFilename: "{app}\{#AppExeName}"; IconIndex: 0; AppUserModelID: "{#AppUserModelId}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExeName}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent
#endif

[UninstallDelete]
; install-mode.txt is written by the Pascal code below, not tracked by [Files].
; Inno removes its own files, shortcuts and uninstall entry for this AppId.
; User data under the install directory (per-user `data`) is never listed here,
; so an uninstall keeps it. The old product's AppId is a different key and is
; never touched.
Type: files; Name: "{app}\install-mode.txt"

[Code]
#ifndef IsolatedVerify
const
  IsolatedVerify = False;
#endif
const
  LEGACY_UNINSTALL_KEY = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\PdxNext-Rust';

var
  DirWasRewritten: Boolean;

{ --- small helpers ------------------------------------------------------ }

function NormalizeDir(const Dir: String): String;
begin
  Result := RemoveBackslashUnlessRoot(Trim(Dir));
end;

function SamePath(const A, B: String): Boolean;
begin
  Result := CompareText(NormalizeDir(A), NormalizeDir(B)) = 0;
end;

function ArgValue(const Switch: String): String;
var
  I: Integer;
  Prefix, P: String;
begin
  Result := '';
  Prefix := Lowercase(Switch);
  for I := 1 to ParamCount do
  begin
    P := ParamStr(I);
    if Lowercase(Copy(P, 1, Length(Prefix))) = Prefix then
    begin
      Result := Copy(P, Length(Prefix) + 1, Length(P));
      Exit;
    end;
  end;
end;

function HasSwitch(const Switch: String): Boolean;
var
  I: Integer;
begin
  Result := False;
  for I := 1 to ParamCount do
    if CompareText(Trim(ParamStr(I)), Switch) = 0 then
    begin
      Result := True;
      Exit;
    end;
end;

function DirHasAnyEntry(const Dir: String): Boolean;
var
  FindRec: TFindRec;
begin
  Result := False;
  if not DirExists(Dir) then Exit;
  if FindFirst(AddBackslash(Dir) + '*', FindRec) then
  try
    repeat
      if (FindRec.Name <> '.') and (FindRec.Name <> '..') then
      begin
        Result := True;
        Exit;
      end;
    until not FindNext(FindRec);
  finally
    FindClose(FindRec);
  end;
end;

function DirWritable(const Dir: String): Boolean;
var
  Probe, Candidate, Parent: String;
begin
  Result := False;
  Candidate := NormalizeDir(Dir);
  if Candidate = '' then Exit;
  Parent := ExtractFileDir(Candidate);
  if DirExists(Candidate) then
  begin
    Probe := AddBackslash(Candidate) + '.pdxnext-write-probe.tmp';
    Result := SaveStringToFile(Probe, 'probe', False);
    if Result then DeleteFile(Probe);
    Exit;
  end;
  while (Parent <> '') and (not DirExists(Parent)) do
    Parent := ExtractFileDir(Parent);
  if Parent = '' then Exit;
  Probe := AddBackslash(Parent) + '.pdxnext-write-probe.tmp';
  Result := SaveStringToFile(Probe, 'probe', False);
  if Result then DeleteFile(Probe);
end;

{ --- legacy product protection ------------------------------------------ }

function IsLegacyWinUiDir(const Dir: String): Boolean;
var
  Base: String;
begin
  Base := AddBackslash(NormalizeDir(Dir));
  Result := FileExists(Base + 'PdxLauncher.App.exe') or
    (FileExists(Base + 'unins000.exe') and not FileExists(Base + 'pdxnext-rust.exe')) or
    FileExists(Base + 'PdxLauncher.App.dll');
end;

function IsOurInstall(const Dir: String): Boolean;
var
  Base: String;
begin
  Base := AddBackslash(NormalizeDir(Dir));
  Result := FileExists(Base + 'pdxnext-rust.exe') and
    FileExists(Base + 'install-mode.txt') and not IsLegacyWinUiDir(Dir);
end;

function IsExistingRustInstall(const Dir: String): Boolean;
begin
  Result := IsOurInstall(Dir);
end;

{ The old self-contained Rust setup (installer/src/main.rs) registered the bare
  `PdxNext-Rust` key with InstallLocation/UninstallString/DisplayIcon. Never
  touch the old WinUI `PdxNext` key; only remove the Rust key when it clearly
  belongs to this same installation directory. }
function LegacyKeyPointsHere(const Dir: String): Boolean;
var
  Value, Base, LowerValue, LowerDir: String;
begin
  Result := False;
  Base := Lowercase(AddBackslash(NormalizeDir(Dir)));
  if RegQueryStringValue(HKCU, LEGACY_UNINSTALL_KEY, 'DisplayName', Value) then
    if Pos('pdxnext-rust', Lowercase(Value)) <> 1 then Exit;
  if RegQueryStringValue(HKCU, LEGACY_UNINSTALL_KEY, 'InstallLocation', Value) then
  begin
    if SamePath(Value, Dir) then
    begin
      Result := True;
      Exit;
    end;
  end;
  if RegQueryStringValue(HKCU, LEGACY_UNINSTALL_KEY, 'UninstallString', Value) then
  begin
    LowerValue := Lowercase(Value);
    if Pos(Base, LowerValue) = 1 then
    begin
      Result := True;
      Exit;
    end;
  end;
  if RegQueryStringValue(HKCU, LEGACY_UNINSTALL_KEY, 'DisplayIcon', Value) then
  begin
    LowerValue := Lowercase(Value);
    if Pos(Base, LowerValue) = 1 then
    begin
      Result := True;
      Exit;
    end;
  end;
  if IsAdminInstallMode then
  begin
    if RegQueryStringValue(HKLM, LEGACY_UNINSTALL_KEY, 'InstallLocation', Value) then
      if SamePath(Value, Dir) then
      begin
        Result := True;
        Exit;
      end;
  end;
end;

procedure RemoveLegacyUninstallEntry(const Dir: String);
begin
#ifndef IsolatedVerify
  if IsolatedVerify then Exit;
  if not LegacyKeyPointsHere(Dir) then Exit;
  RegDeleteKeyIncludingSubkeys(HKCU, LEGACY_UNINSTALL_KEY);
  if IsAdminInstallMode then
    RegDeleteKeyIncludingSubkeys(HKLM, LEGACY_UNINSTALL_KEY);
#endif
end;

{ --- install directory resolution ---------------------------------------- }

{ Resolve a user-picked folder:
  - an existing Rust install (pdxnext-rust.exe + install-mode.txt) upgrades in place;
  - a folder whose name already ends in PdxNext-Rust is used as the install root;
  - any other folder is treated as a parent/apps directory and gets an
    independent `PdxNext-Rust` child, so picking a games folder never scatters
    the executable into it. }
function ResolveInstallDir(const Picked: String): String;
var
  Dir: String;
begin
  Dir := NormalizeDir(Picked);
  if Dir = '' then
  begin
    Result := ExpandConstant('{autopf}\PdxNext-Rust');
    Exit;
  end;
  if IsOurInstall(Dir) then
  begin
    Result := Dir;
    Exit;
  end;
  if CompareText(ExtractFileName(Dir), 'PdxNext-Rust') = 0 then
  begin
    Result := Dir;
    Exit;
  end;
  if IsOurInstall(AddBackslash(Dir) + 'PdxNext-Rust') then
  begin
    Result := AddBackslash(Dir) + 'PdxNext-Rust';
    Exit;
  end;
  Result := AddBackslash(Dir) + 'PdxNext-Rust';
end;

function ValidateInstallDir(const Dir: String; out Message: String): Boolean;
var
  Final: String;
begin
  Result := True;
  Message := '';
  Final := ResolveInstallDir(Dir);
  if IsLegacyWinUiDir(Final) or IsLegacyWinUiDir(Dir) then
  begin
    Message := '这是旧版 PdxNext（WinUI）的安装目录。' + #13#10 +
      '请选择独立的 PdxNext-Rust 目录；新版不会覆盖或删除旧版。';
    Result := False;
    Exit;
  end;
  if not DirWritable(Final) then
  begin
    Message := '所选目录不可写：' + Final + #13#10 +
      '请选择当前用户可写的位置，例如 ' + ExpandConstant('{localappdata}') +
      '\Programs\PdxNext-Rust。' + #13#10 +
      '如需全局安装，请由你自行以管理员身份运行安装器并使用 /ALLUSERS；' +
      '安装器不会静默提升权限。';
    Result := False;
    Exit;
  end;
end;

{ --- wizard hooks ------------------------------------------------------- }

procedure InitializeWizard();
var
  Picked: String;
begin
  { Inno runs InitializeWizard in silent mode too; rewriting DirEdit here is
    what makes /VERYSILENT /DIR=<parent> land in the independent child. }
  Picked := WizardForm.DirEdit.Text;
  if ArgValue('/DIR=') = '' then
  begin
    { A native Inno upgrade already prefilled the previous installation
      directory (custom directories included). Keep it: the legacy self-made
      Rust setup may point at an older copy that must not override it. }
    if not IsOurInstall(Picked) then
    begin
      { First migration from the legacy self-made per-user Rust installer:
        only reuse a directory that does not contain the WinUI product or its
        uninstaller. The old WinUI folder can also contain stray Rust-era
        markers, so those markers are never sufficient to permit an overwrite. }
      Picked := '';
      if RegQueryStringValue(HKCU, LEGACY_UNINSTALL_KEY, 'InstallLocation', Picked) then
      begin
        if IsLegacyWinUiDir(Picked) or not DirExists(Picked) then
          Picked := '';
      end;
      if Picked = '' then
      begin
        if IsOurInstall(ExpandConstant('{localappdata}\Programs\PdxNext')) then
          Picked := ExpandConstant('{localappdata}\Programs\PdxNext');
      end;
    end;
    if Picked <> '' then
      WizardForm.DirEdit.Text := Picked;
  end;


  if not IsLegacyWinUiDir(WizardForm.DirEdit.Text) then
    WizardForm.DirEdit.Text := ResolveInstallDir(WizardForm.DirEdit.Text);
  DirWasRewritten := True;
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  if CurPageID = wpSelectDir then
  begin
    if not IsLegacyWinUiDir(WizardForm.DirEdit.Text) then
      WizardForm.DirEdit.Text := ResolveInstallDir(WizardForm.DirEdit.Text);
  end;
end;

function NextButtonClick(CurPageID: Integer): Boolean;
var
  Message, Final: String;
begin
  Result := True;
  if CurPageID = wpSelectDir then
  begin
    if not ValidateInstallDir(WizardForm.DirEdit.Text, Message) then
    begin
      MsgBox(Message, mbError, MB_OK);
      Result := False;
      Exit;
    end;
    Final := ResolveInstallDir(WizardForm.DirEdit.Text);
    WizardForm.DirEdit.Text := Final;
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Message: String;
begin
  NeedsRestart := False;
  Result := '';
  if not ValidateInstallDir(WizardDirValue, Message) then
  begin
    { Returning a non-empty string aborts the install in both modes; the
      interactive Next button already returned to the directory page, so this
      only triggers if the target became invalid after leaving that page. }
    if not WizardSilent then
      MsgBox(Message, mbError, MB_OK);
    Result := Message;
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Mode, Marker: String;
begin
  if CurStep = ssPostInstall then
  begin
    if IsAdminInstallMode then
      Mode := 'perMachine'
    else
      Mode := 'perUser';
    Marker := ExpandConstant('{app}\install-mode.txt');
    ForceDirectories(ExpandConstant('{app}'));
    SaveStringToFile(Marker, Mode + #13#10, False);
    { Remove the stale helper from the legacy Rust setup only after the new
      binary and marker are in place. User data is never touched. }
    DeleteFile(ExpandConstant('{app}\uninstall-pdxnext.exe'));
    RemoveLegacyUninstallEntry(ExpandConstant('{app}'));
  end;
end;
