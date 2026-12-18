Unicode True
!include "MUI2.nsh"
!include "x64.nsh"
!include "LogicLib.nsh"
!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\ProjectPeek"
Name "Project Peek"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\Project Peek"
RequestExecutionLevel user
SetCompressor /SOLID lzma
SetCompressorDictSize 32
SetDatablockOptimize on
AllowSkipFiles off
!define MUI_ICON "ProjectPeek.ico"
!define MUI_UNICON "ProjectPeek.ico"
!define MUI_ABORTWARNING
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "English"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Project Peek"
VIAddVersionKey "FileDescription" "Project Peek Installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Project Peek"

; Do not kill a desktop, a headless daemon, or an active MCP client.
!macro CheckClosed NAME LABEL
  IfFileExists "$INSTDIR\${NAME}" 0 next_${LABEL}
  retry_${LABEL}:
    System::Call 'kernel32::CreateFileW(w "$INSTDIR\${NAME}", i 0x40000000, i 0, p 0, i 3, i 0, p 0) p.r0'
    IntCmp $0 -1 0 close_${LABEL} close_${LABEL}
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "请先退出 Project Peek、后台服务和已连接的 MCP 客户端，再重试。$\r$\nClose Project Peek and connected MCP clients before continuing." /SD IDCANCEL IDRETRY retry_${LABEL}
    Abort
  close_${LABEL}:
    System::Call 'kernel32::CloseHandle(p r0)'
  next_${LABEL}:
!macroend

!macro CheckFiles
  !insertmacro CheckClosed "project-peek-desktop.exe" desktop
  !insertmacro CheckClosed "project-peek-daemon.exe" daemon
  !insertmacro CheckClosed "project-peek-mcp.exe" mcp
!macroend

Function .onInit
  ${IfNot} ${IsNativeAMD64}
    MessageBox MB_ICONSTOP|MB_OK "Project Peek requires Windows x64." /SD IDOK
    Abort
  ${EndIf}
FunctionEnd

Section "Project Peek"
  SetShellVarContext current
  SetRegView 64
  !insertmacro CheckFiles
  SetOutPath "$INSTDIR"
  File "${BIN}/project-peek-desktop.exe"
  File "${BIN}/project-peek-daemon.exe"
  File "${BIN}/project-peek-mcp.exe"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Project Peek.lnk" "$INSTDIR\project-peek-desktop.exe"
  WriteRegStr HKCU "${KEY}" "DisplayName" "Project Peek"
  WriteRegStr HKCU "${KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${KEY}" "DisplayIcon" "$INSTDIR\project-peek-desktop.exe"
  WriteRegStr HKCU "${KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${KEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  SetRegView 64
  !insertmacro CheckFiles
  Delete "$SMPROGRAMS\Project Peek.lnk"
  Delete "$INSTDIR\project-peek-desktop.exe"
  Delete "$INSTDIR\project-peek-daemon.exe"
  Delete "$INSTDIR\project-peek-mcp.exe"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "${KEY}"
SectionEnd
