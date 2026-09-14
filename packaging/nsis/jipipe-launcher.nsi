!define APPNAME "JIPipe Launcher"
!define APPVERSION "2.0.0"
!define COMPANYNAME "HKI Jena"

Name "${APPNAME}"
OutFile "jipipe-launcher-win64-installer.exe"
InstallDir "$LocalAppData\JIPipeLauncher"
RequestExecutionLevel user
ShowInstDetails show

Page directory
Page components
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles

Section "JIPipe Launcher (required)" SecCore
    SectionIn RO
    SetOutPath "$INSTDIR"
    File "jipipe-launcher-win64.exe"
    WriteUninstaller "$INSTDIR\uninstall.exe"
SectionEnd

Section "Start Menu shortcuts" SecStartMenu
    CreateDirectory "$SMPROGRAMS\JIPipe"
    CreateShortCut "$SMPROGRAMS\JIPipe\JIPipe Snapshot.lnk" "$INSTDIR\jipipe-launcher-win64.exe" "--mode jipipe" "$INSTDIR\jipipe-launcher-win64.exe" 0
    CreateShortCut "$SMPROGRAMS\JIPipe\ImageJ (JIPipe Snapshot).lnk" "$INSTDIR\jipipe-launcher-win64.exe" "--mode imagej" "$INSTDIR\jipipe-launcher-win64.exe" 0
    CreateShortCut "$SMPROGRAMS\JIPipe\Uninstall JIPipe Launcher.lnk" "$INSTDIR\uninstall.exe" "" "$INSTDIR\uninstall.exe" 0
SectionEnd

Section "Desktop shortcuts" SecDesktop
    CreateShortCut "$DESKTOP\JIPipe Snapshot.lnk" "$INSTDIR\jipipe-launcher-win64.exe" "--mode jipipe" "$INSTDIR\jipipe-launcher-win64.exe" 0
    CreateShortCut "$DESKTOP\ImageJ (JIPipe Snapshot).lnk" "$INSTDIR\jipipe-launcher-win64.exe" "--mode imagej" "$INSTDIR\jipipe-launcher-win64.exe" 0
SectionEnd

Section "Uninstall"
    Delete "$INSTDIR\jipipe-launcher-win64.exe"
    Delete "$INSTDIR\uninstall.exe"
    RMDir "$INSTDIR"
    Delete "$SMPROGRAMS\JIPipe\JIPipe Snapshot.lnk"
    Delete "$SMPROGRAMS\JIPipe\ImageJ (JIPipe Snapshot).lnk"
    Delete "$SMPROGRAMS\JIPipe\Uninstall JIPipe Launcher.lnk"
    RMDir "$SMPROGRAMS\JIPipe"
    Delete "$DESKTOP\JIPipe Snapshot.lnk"
    Delete "$DESKTOP\ImageJ (JIPipe Snapshot).lnk"
SectionEnd
