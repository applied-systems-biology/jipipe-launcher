;-------------------------------------------------------------------------------
; Includes
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "WinVer.nsh"
!include "x64.nsh"

;-------------------------------------------------------------------------------
; Constants
!define APPNAME "JIPipe Launcher"
!define APPVERSION "2.1.1"
!define COMPANYNAME "HKI Jena"
!define APPDESCRIPTION "Launcher for JIPipe snapshots"
!define COPYRIGHT "Copyright (c) 2024 HKI Jena"

;-------------------------------------------------------------------------------
; Attributes
Name "${APPNAME}"
OutFile "jipipe-launcher-win64-installer.exe"
InstallDir "$LocalAppData\JIPipeLauncher"
InstallDirRegKey HKCU "Software\HKIJena\JIPipeLauncher" "InstallLocation"
RequestExecutionLevel user
ShowInstDetails show

;-------------------------------------------------------------------------------
; Version Info
VIProductVersion "2.1.1.0"
VIAddVersionKey "ProductName" "${APPNAME}"
VIAddVersionKey "ProductVersion" "${APPVERSION}"
VIAddVersionKey "FileDescription" "${APPDESCRIPTION}"
VIAddVersionKey "LegalCopyright" "${COPYRIGHT}"
VIAddVersionKey "FileVersion" "2.1.1.0"

;-------------------------------------------------------------------------------
; Modern UI Appearance
!define MUI_ICON "icons\jipipe.ico"
!define MUI_HEADERIMAGE
!define MUI_HEADERIMAGE_BITMAP "header.bmp"
!define MUI_WELCOMEFINISHPAGE_BITMAP "wizard.bmp"
!define MUI_FINISHPAGE_NOAUTOCLOSE

;-------------------------------------------------------------------------------
; Installer Pages
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "LICENSE.txt"
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

;-------------------------------------------------------------------------------
; Uninstaller Pages
!insertmacro MUI_UNPAGE_WELCOME
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_UNPAGE_FINISH

;-------------------------------------------------------------------------------
; Languages
!insertmacro MUI_LANGUAGE "English"

;-------------------------------------------------------------------------------
; Installer Sections
Section "JIPipe Launcher (required)" SecCore
    SectionIn RO
    SetOutPath "$INSTDIR"
    File "jipipe-launcher-win64.exe"
    CreateDirectory "$INSTDIR\icons"
    SetOutPath "$INSTDIR\icons"
    File "icons\jipipe.ico"
    File "icons\fiji.ico"
    SetOutPath "$INSTDIR"
    WriteUninstaller "$INSTDIR\uninstall.exe"

    ; Store install location for upgrade detection
    WriteRegStr HKCU "Software\HKIJena\JIPipeLauncher" "InstallLocation" "$INSTDIR"

    ; Register in Windows Settings > Apps
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\JIPipeLauncher" "DisplayName" "${APPNAME}"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\JIPipeLauncher" "UninstallString" "$\"$INSTDIR\uninstall.exe$'"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\JIPipeLauncher" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\JIPipeLauncher" "DisplayIcon" "$INSTDIR\icons\jipipe.ico"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\JIPipeLauncher" "Publisher" "${COMPANYNAME}"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\JIPipeLauncher" "DisplayVersion" "${APPVERSION}"
    WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\JIPipeLauncher" "NoModify" 1
    WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\JIPipeLauncher" "NoRepair" 1
SectionEnd

Section "Start Menu shortcuts" SecStartMenu
    CreateDirectory "$SMPROGRAMS\JIPipe"
    CreateShortCut "$SMPROGRAMS\JIPipe\JIPipe Snapshot.lnk" "$INSTDIR\jipipe-launcher-win64.exe" "--mode jipipe" "$INSTDIR\icons\jipipe.ico" 0
    CreateShortCut "$SMPROGRAMS\JIPipe\ImageJ (JIPipe Snapshot).lnk" "$INSTDIR\jipipe-launcher-win64.exe" "--mode imagej" "$INSTDIR\icons\fiji.ico" 0
    CreateShortCut "$SMPROGRAMS\JIPipe\Uninstall JIPipe Launcher.lnk" "$INSTDIR\uninstall.exe" "" "$INSTDIR\icons\jipipe.ico" 0
SectionEnd

Section "Desktop shortcuts" SecDesktop
    CreateShortCut "$DESKTOP\JIPipe Snapshot.lnk" "$INSTDIR\jipipe-launcher-win64.exe" "--mode jipipe" "$INSTDIR\icons\jipipe.ico" 0
    CreateShortCut "$DESKTOP\ImageJ (JIPipe Snapshot).lnk" "$INSTDIR\jipipe-launcher-win64.exe" "--mode imagej" "$INSTDIR\icons\fiji.ico" 0
SectionEnd

;-------------------------------------------------------------------------------
; Uninstaller Sections
Section "Uninstall"
    Delete "$INSTDIR\jipipe-launcher-win64.exe"
    Delete "$INSTDIR\uninstall.exe"
    Delete "$INSTDIR\icons\jipipe.ico"
    Delete "$INSTDIR\icons\fiji.ico"
    RMDir "$INSTDIR\icons"
    RMDir "$INSTDIR"

    Delete "$SMPROGRAMS\JIPipe\JIPipe Snapshot.lnk"
    Delete "$SMPROGRAMS\JIPipe\ImageJ (JIPipe Snapshot).lnk"
    Delete "$SMPROGRAMS\JIPipe\Uninstall JIPipe Launcher.lnk"
    RMDir "$SMPROGRAMS\JIPipe"

    Delete "$DESKTOP\JIPipe Snapshot.lnk"
    Delete "$DESKTOP\ImageJ (JIPipe Snapshot).lnk"

    DeleteRegKey HKCU "Software\HKIJena\JIPipeLauncher"
    DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\JIPipeLauncher"
SectionEnd
