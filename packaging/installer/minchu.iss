; The installer that winget and Chocolatey run. Built by packaging/build.ps1, which passes Version
; and Exe. It installs for the current user without administrator rights, or with /ALLUSERS for
; everyone, which Chocolatey does.

[Setup]
; Never change AppId: it is how an update finds the installed copy.
AppId={{246979B7-5DAF-45EB-8CC5-F5E14FC26565}
AppName=Minchu
AppVersion={#Version}
AppPublisher=spoo-bar
AppPublisherURL=https://github.com/spoo-bar/minching
DefaultDirName={autopf}\Minchu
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
SetupIconFile=..\..\assets\minchu.ico
UninstallDisplayIcon={app}\minchu.exe
OutputDir=..\..\dist
OutputBaseFilename=Minchu-Setup
WizardStyle=modern

[Files]
Source: "{#Exe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"

[Icons]
Name: "{autoprograms}\Minchu"; Filename: "{app}\minchu.exe"

[Run]
Filename: "{app}\minchu.exe"; Description: "{cm:LaunchProgram,Minchu}"; Flags: nowait postinstall skipifsilent

[Registry]
; Minchu adds this itself when it starts. The uninstaller only removes it.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueName: "Minchu"; ValueType: none; Flags: dontcreatekey uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\Minchu.md"; ValueType: none; Flags: dontcreatekey uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\.md\OpenWithProgids"; ValueName: "Minchu.md"; ValueType: none; Flags: dontcreatekey uninsdeletevalue
Root: HKCU; Subkey: "Software\Minchu"; ValueType: none; Flags: dontcreatekey uninsdeletekey
Root: HKCU; Subkey: "Software\RegisteredApplications"; ValueName: "Minchu"; ValueType: none; Flags: dontcreatekey uninsdeletevalue

[Code]
// Closing the window leaves Minchu running in the tray, so ask it to quit.
procedure QuitMinchu(Exe: String);
var
  Code, Attempt: Integer;
begin
  if not CheckForMutexes('Minchu.Running') or not FileExists(Exe) then
    Exit;
  Exec(Exe, '--quit', '', SW_HIDE, ewWaitUntilTerminated, Code);
  for Attempt := 1 to 50 do
  begin
    if not CheckForMutexes('Minchu.Running') then
      Exit;
    Sleep(100);
  end;
end;

// Setup closes what still runs after this, but the uninstaller cannot.
function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  QuitMinchu(ExpandConstant('{app}\minchu.exe'));
  Result := '';
end;

function InitializeUninstall(): Boolean;
begin
  Result := True;
  QuitMinchu(ExpandConstant('{app}\minchu.exe'));
  while Result and CheckForMutexes('Minchu.Running') do
    Result := SuppressibleMsgBox('Quit Minchu to uninstall it. Its icon is beside the clock.',
      mbError, MB_RETRYCANCEL, IDCANCEL) = IDRETRY;
end;
