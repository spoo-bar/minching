; The installer that winget and Chocolatey run. Built by packaging/build.ps1, which passes Version
; and Exe. It installs for the current user without administrator rights, or with /ALLUSERS for
; everyone, which Chocolatey does.

[Setup]
; Never change AppId: it is how an update finds the installed copy.
AppId={{246979B7-5DAF-45EB-8CC5-F5E14FC26565}
AppName=Minching
AppVersion={#Version}
AppPublisher=spoo-bar
AppPublisherURL=https://github.com/spoo-bar/minching
DefaultDirName={autopf}\Minching
DisableProgramGroupPage=yes
DisableDirPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=commandline
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.22000
CloseApplications=yes
RestartApplications=no
LicenseFile=..\..\LICENSE
SetupIconFile=..\..\assets\minching.ico
UninstallDisplayIcon={app}\minching.exe
OutputDir=..\..\dist
OutputBaseFilename=Minching-Setup
WizardStyle=modern

[Files]
Source: "{#Exe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"
Source: "..\..\assets\OFL.txt"; DestDir: "{app}"

[Icons]
Name: "{autoprograms}\Minching"; Filename: "{app}\minching.exe"

[Run]
Filename: "{app}\minching.exe"; Description: "{cm:LaunchProgram,Minching}"; Flags: nowait postinstall skipifsilent

[Registry]
; Minching adds this itself when it starts. The uninstaller only removes it.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueName: "Minching"; ValueType: none; Flags: dontcreatekey uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\Minching.md"; ValueType: none; Flags: dontcreatekey uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\.md\OpenWithProgids"; ValueName: "Minching.md"; ValueType: none; Flags: dontcreatekey uninsdeletevalue
Root: HKCU; Subkey: "Software\Minching"; ValueType: none; Flags: dontcreatekey uninsdeletekey
Root: HKCU; Subkey: "Software\RegisteredApplications"; ValueName: "Minching"; ValueType: none; Flags: dontcreatekey uninsdeletevalue

[Code]
// Closing the window leaves Minching running in the tray, so ask it to quit.
procedure QuitMinching(Exe: String);
var
  Code, Attempt: Integer;
begin
  if not CheckForMutexes('Minching.Running') or not FileExists(Exe) then
    Exit;
  Exec(Exe, '--quit', '', SW_HIDE, ewWaitUntilTerminated, Code);
  for Attempt := 1 to 50 do
  begin
    if not CheckForMutexes('Minching.Running') then
      Exit;
    Sleep(100);
  end;
end;

// Setup closes what still runs after this, but the uninstaller cannot.
function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  QuitMinching(ExpandConstant('{app}\minching.exe'));
  Result := '';
end;

function InitializeUninstall(): Boolean;
begin
  Result := True;
  QuitMinching(ExpandConstant('{app}\minching.exe'));
  while Result and CheckForMutexes('Minching.Running') do
    Result := SuppressibleMsgBox('Quit Minching to uninstall it. Its icon is beside the clock.',
      mbError, MB_RETRYCANCEL, IDCANCEL) = IDRETRY;
end;
