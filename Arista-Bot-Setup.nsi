!include "MUI2.nsh"

Name "Arista Bot v0.2.0"
OutFile "C:\Users\taren\Documents\Arista-Bot-Setup-v0.2.0.exe"
InstallDir "$LOCALAPPDATA\AristaBot\v0.2.0"
InstallDirRegKey HKCU "Software\AristaBot\v0.2.0" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma
Icon "C:\Proyectos-agy\evobot\murder-bot\arista-bot.ico"
UninstallIcon "C:\Proyectos-agy\evobot\murder-bot\arista-bot.ico"

!define MUI_ICON "C:\Proyectos-agy\evobot\murder-bot\arista-bot.ico"
!define MUI_UNICON "C:\Proyectos-agy\evobot\murder-bot\arista-bot.ico"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Spanish"

Section "Arista Bot"
  SetOutPath "$INSTDIR"
  File /r "C:\Users\taren\Documents\Arista Bot v0.2.0\*.*"

  CreateDirectory "$SMPROGRAMS\Arista Bot"
  CreateShortCut "$DESKTOP\Arista Bot v0.2.0.lnk" "$INSTDIR\start-dry-run.bat" "" "$INSTDIR\arista-bot.ico" 0
  CreateShortCut "$SMPROGRAMS\Arista Bot\Arista Bot v0.2.0 (Seguro).lnk" "$INSTDIR\start-dry-run.bat" "" "$INSTDIR\arista-bot.ico" 0
  CreateShortCut "$SMPROGRAMS\Arista Bot\Instalar OCR.lnk" "$INSTDIR\setup-ocr.bat" "" "$INSTDIR\arista-bot.ico" 0
  CreateShortCut "$SMPROGRAMS\Arista Bot\Desinstalar Arista Bot.lnk" "$INSTDIR\Uninstall.exe"

  WriteUninstaller "$INSTDIR\Uninstall.exe"
  WriteRegStr HKCU "Software\AristaBot\v0.2.0" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AristaBot-v0.2.0" "DisplayName" "Arista Bot v0.2.0"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AristaBot-v0.2.0" "DisplayIcon" "$INSTDIR\arista-bot.ico"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AristaBot-v0.2.0" "Publisher" "Arista Bot"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AristaBot-v0.2.0" "UninstallString" "$INSTDIR\Uninstall.exe"
SectionEnd

Section "Uninstall"
  Delete "$DESKTOP\Arista Bot v0.2.0.lnk"
  Delete "$SMPROGRAMS\Arista Bot\Arista Bot v0.2.0 (Seguro).lnk"
  Delete "$SMPROGRAMS\Arista Bot\Instalar OCR.lnk"
  Delete "$SMPROGRAMS\Arista Bot\Desinstalar Arista Bot.lnk"
  RMDir "$SMPROGRAMS\Arista Bot"
  RMDir /r "$INSTDIR"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\AristaBot-v0.2.0"
  DeleteRegKey HKCU "Software\AristaBot\v0.2.0"
SectionEnd
