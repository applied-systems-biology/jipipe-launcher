;-------------------------------------------------------------------------------
; Includes
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "WinVer.nsh"
!include "x64.nsh"

;-------------------------------------------------------------------------------
; Channel parameters (work item #5)
;
; The two launcher products are packaged from this one script; the CI passes
; the channel via makensis /D defines:
;
;   volvox (the successor of the snapshot launcher - it INHERITS the legacy
;   install layout so an existing install is upgraded in place):
;     makensis /DAPPNAME="JIPipe Volvox" /DEXENAME=jipipe-launcher-win64.exe
;              /DPRODUCTSHORTCUT="JIPipe Volvox" /DIMAGEJSHORTCUT="ImageJ (JIPipe Volvox)"
;              /DICONFILE=jipipe-volvox.ico
;              /DOUTFILEBASE=jipipe-volvox-win64-installer
;              /DAPPDESCRIPTION="Rolling releases of JIPipe (Volvox)"
;              /DREMOVELEGACYSNAPSHOTSHORTCUTS
;
;   stable (a new product - its own install dir, registry keys and shortcuts):
;     makensis /DAPPNAME="JIPipe" /DEXENAME=jipipe-launcher-stable-win64.exe
;              /DINSTALLDIRNAME=JIPipeLauncherStable /DREGROOTNAME=JIPipeLauncherStable
;              /DUNINSTALLID=JIPipeLauncherStable /DPRODUCTSHORTCUT="JIPipe"
;              /DIMAGEJSHORTCUT="ImageJ (JIPipe)" /DOUTFILEBASE=jipipe-stable-win64-installer
;              /DAPPDESCRIPTION="Stable releases of JIPipe"
;              /DREMOVELEGACYSTABLESHORTCUTS
;
; Rename release (#12): APPNAME, APPDESCRIPTION and OUTFILEBASE carry the
; product names. The EXENAME and INSTALLDIRNAME/REGROOTNAME/UNINSTALLID
; values stay: they are the installed exe and the install layout, not
; published asset names.
;
; The defaults below reproduce the historical installer exactly.
!ifndef APPNAME
!define APPNAME "JIPipe Launcher"
!endif
!ifndef APPDESCRIPTION
!define APPDESCRIPTION "Launcher for JIPipe snapshots"
!endif
!ifndef EXENAME
!define EXENAME "jipipe-launcher-win64.exe"
!endif
!ifndef INSTALLDIRNAME
!define INSTALLDIRNAME "JIPipeLauncher"
!endif
!ifndef REGROOTNAME
!define REGROOTNAME "JIPipeLauncher"
!endif
!ifndef UNINSTALLID
!define UNINSTALLID "JIPipeLauncher"
!endif
!ifndef PRODUCTSHORTCUT
!define PRODUCTSHORTCUT "JIPipe Snapshot"
!endif
!ifndef IMAGEJSHORTCUT
!define IMAGEJSHORTCUT "ImageJ (JIPipe Snapshot)"
!endif
!ifndef ICONFILE
!define ICONFILE "jipipe.ico"
!endif
!ifndef OUTFILEBASE
!define OUTFILEBASE "jipipe-launcher-win64-installer"
!endif

;-------------------------------------------------------------------------------
; Constants
; The publish version. CI release pipelines pass it via -DAPPVERSION=X.Y.IID
; (see .gitlab-ci.yml); the 0.0.0 default is only for local manual builds.
!ifndef APPVERSION
!define APPVERSION "0.0.0"
!endif
!define COMPANYNAME "HKI Jena"
!define COPYRIGHT "Copyright (c) 2024 HKI Jena"

;-------------------------------------------------------------------------------
; Attributes
Name "${APPNAME}"
OutFile "${OUTFILEBASE}.exe"
InstallDir "$LocalAppData\${INSTALLDIRNAME}"
InstallDirRegKey HKCU "Software\HKIJena\${REGROOTNAME}" "InstallLocation"
RequestExecutionLevel user
ShowInstDetails show

;-------------------------------------------------------------------------------
; Version Info
VIProductVersion "${APPVERSION}.0"
VIAddVersionKey "ProductName" "${APPNAME}"
VIAddVersionKey "ProductVersion" "${APPVERSION}"
VIAddVersionKey "FileDescription" "${APPDESCRIPTION}"
VIAddVersionKey "LegalCopyright" "${COPYRIGHT}"
VIAddVersionKey "FileVersion" "${APPVERSION}.0"

;-------------------------------------------------------------------------------
; Modern UI Appearance
!define MUI_ICON "icons\${ICONFILE}"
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
Section "Launcher (required)" SecCore
    SectionIn RO
    SetOutPath "$INSTDIR"
    File "${EXENAME}"
    CreateDirectory "$INSTDIR\icons"
    SetOutPath "$INSTDIR\icons"
    File "icons\${ICONFILE}"
    File "icons\fiji.ico"
    SetOutPath "$INSTDIR"
    WriteUninstaller "$INSTDIR\uninstall.exe"

    ; Store install location for upgrade detection
    WriteRegStr HKCU "Software\HKIJena\${REGROOTNAME}" "InstallLocation" "$INSTDIR"

    ; Register in Windows Settings > Apps
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${UNINSTALLID}" "DisplayName" "${APPNAME}"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${UNINSTALLID}" "UninstallString" "$\"$INSTDIR\uninstall.exe$'"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${UNINSTALLID}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${UNINSTALLID}" "DisplayIcon" "$INSTDIR\icons\${ICONFILE}"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${UNINSTALLID}" "Publisher" "${COMPANYNAME}"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${UNINSTALLID}" "DisplayVersion" "${APPVERSION}"
    WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${UNINSTALLID}" "NoModify" 1
    WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${UNINSTALLID}" "NoRepair" 1
SectionEnd

Section "Start Menu shortcuts" SecStartMenu
    ; The volvox installer replaces the snapshot-era shortcuts of the
    ; launcher it succeeds. Rename release (#12): each installer also
    ; drops the uninstall shortcut created under its pre-rename APPNAME
    ; ("Uninstall JIPipe [Stable|Volvox] Launcher.lnk"), which an upgrade
    ; over an older install leaves stale next to the new "Uninstall
    ; ${APPNAME}.lnk". The uninstall shortcuts live only in the Start
    ; menu (the desktop section creates no uninstall shortcut).
    !ifdef REMOVELEGACYSNAPSHOTSHORTCUTS
        Delete "$SMPROGRAMS\JIPipe\JIPipe Snapshot.lnk"
        Delete "$SMPROGRAMS\JIPipe\ImageJ (JIPipe Snapshot).lnk"
        Delete "$SMPROGRAMS\JIPipe\Uninstall JIPipe Launcher.lnk"
        Delete "$SMPROGRAMS\JIPipe\Uninstall JIPipe Volvox Launcher.lnk"
    !endif
    !ifdef REMOVELEGACYSTABLESHORTCUTS
        Delete "$SMPROGRAMS\JIPipe\Uninstall JIPipe Stable Launcher.lnk"
    !endif
    CreateDirectory "$SMPROGRAMS\JIPipe"
    CreateShortCut "$SMPROGRAMS\JIPipe\${PRODUCTSHORTCUT}.lnk" "$INSTDIR\${EXENAME}" "--mode jipipe" "$INSTDIR\icons\${ICONFILE}" 0
    CreateShortCut "$SMPROGRAMS\JIPipe\${IMAGEJSHORTCUT}.lnk" "$INSTDIR\${EXENAME}" "--mode imagej" "$INSTDIR\icons\fiji.ico" 0
    CreateShortCut "$SMPROGRAMS\JIPipe\Uninstall ${APPNAME}.lnk" "$INSTDIR\uninstall.exe" "" "$INSTDIR\icons\${ICONFILE}" 0
SectionEnd

Section "Desktop shortcuts" SecDesktop
    !ifdef REMOVELEGACYSNAPSHOTSHORTCUTS
        Delete "$DESKTOP\JIPipe Snapshot.lnk"
        Delete "$DESKTOP\ImageJ (JIPipe Snapshot).lnk"
    !endif
    CreateShortCut "$DESKTOP\${PRODUCTSHORTCUT}.lnk" "$INSTDIR\${EXENAME}" "--mode jipipe" "$INSTDIR\icons\${ICONFILE}" 0
    CreateShortCut "$DESKTOP\${IMAGEJSHORTCUT}.lnk" "$INSTDIR\${EXENAME}" "--mode imagej" "$INSTDIR\icons\fiji.ico" 0
SectionEnd

;-------------------------------------------------------------------------------
; Uninstaller Sections
;
; Removes ONLY this product's files, shortcuts and registry keys - the two
; products must not touch each other (work item #5, side-by-side install).
; The volvox uninstaller additionally removes the snapshot-era shortcuts of
; the launcher it succeeds (they point at the same legacy install); both
; uninstallers also remove the uninstall shortcut of their pre-rename
; APPNAME (rename release #12).
Section "Uninstall"
    Delete "$INSTDIR\uninstall.exe"
    Delete "$INSTDIR\icons\${ICONFILE}"
    Delete "$INSTDIR\icons\fiji.ico"
    RMDir "$INSTDIR\icons"
    Delete "$INSTDIR\${EXENAME}"
    RMDir "$INSTDIR"

    Delete "$SMPROGRAMS\JIPipe\${PRODUCTSHORTCUT}.lnk"
    Delete "$SMPROGRAMS\JIPipe\${IMAGEJSHORTCUT}.lnk"
    Delete "$SMPROGRAMS\JIPipe\Uninstall ${APPNAME}.lnk"
    Delete "$DESKTOP\${PRODUCTSHORTCUT}.lnk"
    Delete "$DESKTOP\${IMAGEJSHORTCUT}.lnk"

    !ifdef REMOVELEGACYSNAPSHOTSHORTCUTS
        Delete "$SMPROGRAMS\JIPipe\JIPipe Snapshot.lnk"
        Delete "$SMPROGRAMS\JIPipe\ImageJ (JIPipe Snapshot).lnk"
        Delete "$SMPROGRAMS\JIPipe\Uninstall JIPipe Launcher.lnk"
        Delete "$SMPROGRAMS\JIPipe\Uninstall JIPipe Volvox Launcher.lnk"
        Delete "$DESKTOP\JIPipe Snapshot.lnk"
        Delete "$DESKTOP\ImageJ (JIPipe Snapshot).lnk"
    !endif
    !ifdef REMOVELEGACYSTABLESHORTCUTS
        Delete "$SMPROGRAMS\JIPipe\Uninstall JIPipe Stable Launcher.lnk"
    !endif

    DeleteRegKey HKCU "Software\HKIJena\${REGROOTNAME}"
    DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${UNINSTALLID}"
SectionEnd
