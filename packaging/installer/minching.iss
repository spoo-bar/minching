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

[Code]
// Setup closes a running Minching itself, but the uninstaller cannot.
function InitializeUninstall(): Boolean;
begin
  Result := True;
  while Result and CheckForMutexes('Minching.Running') do
    Result := SuppressibleMsgBox('Close Minching to uninstall it.',
      mbError, MB_RETRYCANCEL, IDCANCEL) = IDRETRY;
end;
