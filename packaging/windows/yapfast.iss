; Accord's Windows installer. scripts/package-windows.py compiles it with
; Inno Setup 7 on Windows or under Wine, from the same files as the portable ZIP.
;
; It installs for the person running it, without administrator rights, and can
; start Accord in the tray when they sign in. That is the Run key value
; Settings > Advanced > "Start when you sign in" writes (src/autostart.rs), so
; the installer and the setting turn the same thing on and off.

#ifndef AppVersion
  #error Compile through scripts/package-windows.py, which defines AppVersion, VersionNumber and SourceDir
#endif
; The full preview defines Edition and FileSuffix; the Discord release neither.
; Both share the AppId, so installing one replaces the other.
#ifdef Edition
  #define DisplayName "Accord (" + Edition + ")"
#else
  #define DisplayName "Accord"
  #define FileSuffix ""
#endif

[Setup]
; Windows knows an installed Accord by this; never change it.
AppId={{401610AB-B27E-4CF6-8A58-896DCF372D44}
AppName=Accord
AppVersion={#AppVersion}
AppVerName={#DisplayName} {#AppVersion}
AppPublisher=Accord
VersionInfoVersion={#VersionNumber}
; Per user: %LOCALAPPDATA%\Programs\Accord, with no UAC prompt.
PrivilegesRequired=lowest
DefaultDirName={autopf}\Accord
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputBaseFilename=Accord-{#AppVersion}{#FileSuffix}-windows-x64-setup
SetupIconFile=..\..\assets\icons\app\yapfast.ico
UninstallDisplayIcon={app}\accord.exe
UninstallDisplayName={#DisplayName}
; Accord's own colours. The license is installed, and needs no agreeing to.
WizardStyle=modern dark hidebevels includetitlebar
WizardBackColor=#17142b
WizardImageFile=wizard.png
WizardSmallImageFile=wizard-small.png
WizardSmallImageBackColor=#17142b
DisableReadyPage=yes
DisableWelcomePage=no
Compression=lzma2/max
SolidCompression=yes
; Accord keeps running in the tray with its window closed, so an update or
; uninstall closes it rather than asking.
CloseApplications=force
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Messages]
english.WelcomeLabel1=Hey! Let's set up Accord
english.WelcomeLabel2=Discord, in a window or in your terminal. Light, quick and private.%n%nIt installs just for you, and your login stays on this PC.%n%nAccord isn't made by Discord, whose rules don't allow unofficial apps. Accounts have been banned for using one, so think twice before you link your main one.
english.SelectTasksLabel2=Tick what you want, then click Install.
english.FinishedHeadingLabel=You're all set
english.FinishedLabel=Accord is in your Start menu. The first time, scan its QR code with Discord on your phone.
english.FinishedLabelNoIcons=Accord is installed. The first time, scan its QR code with Discord on your phone.
english.ClickFinish=Have fun!

[CustomMessages]
english.StartOnSignIn=Start Accord automatically when Windows starts
english.StartOnSignInGroup=Startup:

[Tasks]
Name: "startonsignin"; Description: "{cm:StartOnSignIn}"; GroupDescription: "{cm:StartOnSignInGroup}"; Flags: unchecked
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
; README.txt explains the ZIP; the installer needs no instructions.
Source: "{#SourceDir}\*"; Excludes: "README.txt"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\Accord"; Filename: "{app}\accord.exe"
#if FileExists(AddBackslash(SourceDir) + "accord-tui.exe")
  #define Terminal
Name: "{autoprograms}\Accord in a terminal"; Filename: "{app}\accord-tui.exe"; WorkingDir: "{%USERPROFILE}"; IconFilename: "{app}\accord.exe"
#endif
Name: "{autodesktop}\Accord"; Filename: "{app}\accord.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Accord"; ValueData: """{app}\accord.exe"" --background"; Tasks: startonsignin
; Chosen here, it starts even if Task Manager had turned it off before.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"; ValueType: none; ValueName: "Accord"; Flags: deletevalue dontcreatekey; Tasks: startonsignin
; Accord's own links open here; claiming Discord's stays the person's choice.
Root: HKCU; Subkey: "Software\Classes\accord"; ValueType: string; ValueName: ""; ValueData: "URL:Accord Protocol"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\accord"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\accord\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\accord.exe"",0"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\accord\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\accord.exe"" --open-link ""%1"""; Flags: uninsdeletekey
; Settings keeps the app discord:// links opened before claiming them here;
; uninstalling gives them back (below) and drops what was kept.
Root: HKCU; Subkey: "Software\Accord"; Flags: uninsdeletekeyifempty dontcreatekey
Root: HKCU; Subkey: "Software\Accord\DiscordProtocol"; Flags: uninsdeletekey dontcreatekey
; Each start registers Accord's name and icon for its notifications
; (src/notify.rs); uninstalling forgets them.
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\local.accord.Accord"; Flags: uninsdeletekey dontcreatekey
; Uninstalling stops starting at sign-in, however it was turned on.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "Accord"; Flags: uninsdeletevalue dontcreatekey
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"; ValueType: none; ValueName: "Accord"; Flags: uninsdeletevalue dontcreatekey

[Run]
Filename: "{app}\accord.exe"; Description: "{cm:LaunchProgram,Accord}"; Flags: nowait postinstall skipifsilent
#ifdef Terminal
Filename: "{app}\accord-tui.exe"; Description: "{cm:LaunchProgram,Accord in a terminal}"; Flags: nowait postinstall skipifsilent unchecked
#endif

[UninstallRun]
; Before the files go: discord:// links open in the app that had them again,
; if Settings claimed them for this Accord.
Filename: "{app}\accord.exe"; Parameters: "--release-discord-links"; Flags: runhidden waituntilterminated; RunOnceId: "ReleaseDiscordLinks"

[Code]
// Without a page that asks once more, this is the last one before it installs.
procedure CurPageChanged(CurPageID: Integer);
begin
  if CurPageID = wpSelectTasks then
    WizardForm.NextButton.Caption := SetupMessage(msgButtonInstall);
end;
