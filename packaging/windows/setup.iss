; MarkType Windows Inno Setup Script

#ifndef AppVersion
  #define AppVersion "0.8.0"
#endif
#ifndef AppNumericVersion
  #define AppNumericVersion AppVersion
#endif

[Setup]
AppId={{8F6C2C4E-42A1-4F3B-9B9A-6E1C4C0D2026}
AppName=MarkType
AppVersion={#AppVersion}
VersionInfoVersion={#AppNumericVersion}
VersionInfoTextVersion={#AppVersion}
VersionInfoProductVersion={#AppNumericVersion}
VersionInfoProductTextVersion={#AppVersion}
AppPublisher=MarkType
DefaultDirName={localappdata}\Programs\MarkType
DefaultGroupName=MarkType
SetupIconFile=..\..\assets\icons\marktype.ico
UninstallDisplayIcon={app}\marktype.exe
OutputDir=..\..\dist
OutputBaseFilename=MarkType-windows-x64-setup
Compression=lzma2/ultra64
SolidCompression=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional tasks:"
Name: "assocmd"; Description: "Associate .md and .markdown files with MarkType"; GroupDescription: "File associations:"

[Files]
Source: "..\..\dist\MarkType\marktype.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\dist\MarkType\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\dist\MarkType\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\dist\MarkType\THIRD_PARTY_NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\dist\MarkType\docs\PDF_EXPORT.md"; DestDir: "{app}\docs"; Flags: ignoreversion
Source: "..\..\dist\MarkType\docs\WRITING_TOOLS.md"; DestDir: "{app}\docs"; Flags: ignoreversion
Source: "..\..\dist\MarkType\docs\template-gallery.png"; DestDir: "{app}\docs"; Flags: ignoreversion
Source: "..\..\dist\MarkType\assets\icons\marktype.svg"; DestDir: "{app}\assets\icons"; Flags: ignoreversion
Source: "..\..\dist\MarkType\assets\template-samples\formal-spec\zh-body.png"; DestDir: "{app}\assets\template-samples\formal-spec"; Flags: ignoreversion
Source: "..\..\dist\MarkType\assets\template-samples\field-notes\en-body.png"; DestDir: "{app}\assets\template-samples\field-notes"; Flags: ignoreversion
Source: "..\..\dist\MarkType\docs\ARCHITECTURE.md"; DestDir: "{app}\docs"; Flags: ignoreversion
Source: "..\..\dist\MarkType\docs\PERFORMANCE.md"; DestDir: "{app}\docs"; Flags: ignoreversion
Source: "..\..\dist\MarkType\docs\images\workbench-overview.svg"; DestDir: "{app}\docs\images"; Flags: ignoreversion
Source: "..\..\dist\MarkType\docs\images\markdown-comparison.png"; DestDir: "{app}\docs\images"; Flags: ignoreversion
Source: "..\..\dist\MarkType\docs\images\image-workflow.svg"; DestDir: "{app}\docs\images"; Flags: ignoreversion
Source: "..\..\dist\MarkType\docs\images\html-reader.png"; DestDir: "{app}\docs\images"; Flags: ignoreversion
Source: "..\..\dist\MarkType\docs\images\templates-technical.png"; DestDir: "{app}\docs\images"; Flags: ignoreversion
Source: "..\..\dist\MarkType\docs\images\templates-writing.png"; DestDir: "{app}\docs\images"; Flags: ignoreversion
Source: "..\..\dist\MarkType\docs\images\formal-spec-detail.png"; DestDir: "{app}\docs\images"; Flags: ignoreversion
Source: "..\..\dist\MarkType\docs\images\field-notes-detail.png"; DestDir: "{app}\docs\images"; Flags: ignoreversion
Source: "..\..\dist\MarkType\docs\images\heading-navigation.svg"; DestDir: "{app}\docs\images"; Flags: ignoreversion
Source: "..\..\dist\MarkType\docs\images\theme-pairs.svg"; DestDir: "{app}\docs\images"; Flags: ignoreversion

[Icons]
Name: "{group}\MarkType"; Filename: "{app}\marktype.exe"
Name: "{autodesktop}\MarkType"; Filename: "{app}\marktype.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Classes\MarkType.Markdown"; ValueType: string; ValueData: "Markdown Document (MarkType)"; Flags: uninsdeletekey; Tasks: assocmd
Root: HKCU; Subkey: "Software\Classes\MarkType.Markdown\DefaultIcon"; ValueType: string; ValueData: """{app}\marktype.exe"",0"; Tasks: assocmd
Root: HKCU; Subkey: "Software\Classes\MarkType.Markdown\shell\open\command"; ValueType: string; ValueData: """{app}\marktype.exe"" ""%1"""; Tasks: assocmd
Root: HKCU; Subkey: "Software\Classes\.md\OpenWithProgids"; ValueType: string; ValueName: "MarkType.Markdown"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assocmd
Root: HKCU; Subkey: "Software\Classes\.markdown\OpenWithProgids"; ValueType: string; ValueName: "MarkType.Markdown"; ValueData: ""; Flags: uninsdeletevalue; Tasks: assocmd

[Run]
Filename: "{app}\marktype.exe"; Description: "Launch MarkType"; Flags: nowait postinstall skipifsilent
