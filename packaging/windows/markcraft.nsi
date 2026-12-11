; MarkCraft installer for Windows (NSIS).
; Built by the GitHub workflow, or by hand on Windows with:
;   cargo build --release
;   makensis /DVERSION=1.1.1 packaging\windows\markcraft.nsi
; It installs for the current user (no administrator password needed), adds
; Start Menu and Desktop shortcuts, "Open with MarkCraft" for Markdown files,
; and an uninstaller in Settings > Apps.

Unicode true
!include "MUI2.nsh"

!ifndef VERSION
  !define VERSION "1.1.1"
!endif
!define APP "MarkCraft"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\MarkCraft"

Name "${APP}"
OutFile "..\..\dist\MarkCraft-${VERSION}-Windows-Setup.exe"
InstallDir "$LOCALAPPDATA\Programs\MarkCraft"
InstallDirRegKey HKCU "Software\MarkCraft" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma

!define MUI_ICON "..\..\assets\icon.ico"
!define MUI_UNICON "..\..\assets\icon.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\MarkCraft.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Open MarkCraft"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "MarkCraft"
VIAddVersionKey "FileDescription" "MarkCraft Setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "MarkCraft"

Section "MarkCraft" SecMain
  SetOutPath "$INSTDIR"
  File "..\..\target\release\MarkCraft.exe"
  File "..\..\assets\icon.ico"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  WriteRegStr HKCU "Software\MarkCraft" "InstallDir" "$INSTDIR"

  ; Shortcuts
  CreateShortcut "$SMPROGRAMS\MarkCraft.lnk" "$INSTDIR\MarkCraft.exe" "" "$INSTDIR\icon.ico"
  CreateShortcut "$DESKTOP\MarkCraft.lnk" "$INSTDIR\MarkCraft.exe" "" "$INSTDIR\icon.ico"

  ; MarkCraft as an editor for Markdown: a file type ("ProgID") it owns...
  WriteRegStr HKCU "Software\Classes\MarkCraft.Markdown" "" "Markdown Document"
  WriteRegStr HKCU "Software\Classes\MarkCraft.Markdown" "FriendlyTypeName" "Markdown Document"
  WriteRegStr HKCU "Software\Classes\MarkCraft.Markdown\DefaultIcon" "" "$INSTDIR\icon.ico"
  WriteRegStr HKCU "Software\Classes\MarkCraft.Markdown\shell" "" "open"
  WriteRegStr HKCU "Software\Classes\MarkCraft.Markdown\shell\open" "" "Edit with MarkCraft"
  WriteRegStr HKCU "Software\Classes\MarkCraft.Markdown\shell\open\command" "" '"$INSTDIR\MarkCraft.exe" "%1"'
  WriteRegStr HKCU "Software\Classes\MarkCraft.Markdown\shell\edit\command" "" '"$INSTDIR\MarkCraft.exe" "%1"'
  ; ...offered for .md / .markdown files ("Open with" list and the first-open prompt)...
  WriteRegStr HKCU "Software\Classes\.md\OpenWithProgids" "MarkCraft.Markdown" ""
  WriteRegStr HKCU "Software\Classes\.markdown\OpenWithProgids" "MarkCraft.Markdown" ""
  WriteRegStr HKCU "Software\Classes\.mdown\OpenWithProgids" "MarkCraft.Markdown" ""
  ; ...and listed in Settings > Default apps.
  WriteRegStr HKCU "Software\MarkCraft\Capabilities" "ApplicationName" "MarkCraft"
  WriteRegStr HKCU "Software\MarkCraft\Capabilities" "ApplicationDescription" "Markdown editor"
  WriteRegStr HKCU "Software\MarkCraft\Capabilities\FileAssociations" ".md" "MarkCraft.Markdown"
  WriteRegStr HKCU "Software\MarkCraft\Capabilities\FileAssociations" ".markdown" "MarkCraft.Markdown"
  WriteRegStr HKCU "Software\MarkCraft\Capabilities\FileAssociations" ".mdown" "MarkCraft.Markdown"
  WriteRegStr HKCU "Software\RegisteredApplications" "MarkCraft" "Software\MarkCraft\Capabilities"

  ; "Open with MarkCraft" for Markdown and text files
  WriteRegStr HKCU "Software\Classes\Applications\MarkCraft.exe" "FriendlyAppName" "MarkCraft"
  WriteRegStr HKCU "Software\Classes\Applications\MarkCraft.exe\DefaultIcon" "" "$INSTDIR\icon.ico"
  WriteRegStr HKCU "Software\Classes\Applications\MarkCraft.exe\shell\open\command" "" '"$INSTDIR\MarkCraft.exe" "%1"'
  WriteRegStr HKCU "Software\Classes\Applications\MarkCraft.exe\SupportedTypes" ".md" ""
  WriteRegStr HKCU "Software\Classes\Applications\MarkCraft.exe\SupportedTypes" ".markdown" ""
  WriteRegStr HKCU "Software\Classes\Applications\MarkCraft.exe\SupportedTypes" ".txt" ""
  WriteRegStr HKCU "Software\Classes\.md\OpenWithList\MarkCraft.exe" "" ""
  WriteRegStr HKCU "Software\Classes\.markdown\OpenWithList\MarkCraft.exe" "" ""

  ; Settings > Apps entry
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayName" "MarkCraft"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST_KEY}" "Publisher" "MarkCraft"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\icon.ico"
  WriteRegStr HKCU "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1

  ; Tell Explorer the file types changed.
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
SectionEnd

Section "Uninstall"
  Delete "$INSTDIR\MarkCraft.exe"
  Delete "$INSTDIR\icon.ico"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\MarkCraft.lnk"
  Delete "$DESKTOP\MarkCraft.lnk"
  DeleteRegKey HKCU "Software\Classes\Applications\MarkCraft.exe"
  DeleteRegKey HKCU "Software\Classes\.md\OpenWithList\MarkCraft.exe"
  DeleteRegKey HKCU "Software\Classes\.markdown\OpenWithList\MarkCraft.exe"
  DeleteRegKey HKCU "${UNINST_KEY}"
  DeleteRegKey HKCU "Software\MarkCraft"
  DeleteRegKey HKCU "Software\Classes\MarkCraft.Markdown"
  DeleteRegValue HKCU "Software\Classes\.md\OpenWithProgids" "MarkCraft.Markdown"
  DeleteRegValue HKCU "Software\Classes\.markdown\OpenWithProgids" "MarkCraft.Markdown"
  DeleteRegValue HKCU "Software\Classes\.mdown\OpenWithProgids" "MarkCraft.Markdown"
  DeleteRegValue HKCU "Software\RegisteredApplications" "MarkCraft"
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
SectionEnd
