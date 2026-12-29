; The installer of HonkDB for Windows. scripts/release.sh gives the values:
;
;   VERSION  0.4.1            FILES  the folder with the files of the archive
;   OUT      the new program  ICON   HonkDB.ico
;   AGREEMENT  the text of the page: AGREEMENT.txt and LICENSE
;
; Rules, from the security check:
; - It is for one person and asks for no administrator. All goes to one fixed folder in the profile.
; - It uses no plug-in from other people and no network.
; - It never writes into a folder with files that are not from HonkDB.
; - It stops while HonkDB runs, so no program is half new.
; - The removal deletes only the files with these names. It never deletes databases, settings or tokens.

Unicode true
!include MUI2.nsh
!include LogicLib.nsh
!include WinVer.nsh
!include x64.nsh

!define APP "HonkDB"
!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\HonkDB"

Name "${APP} ${VERSION}"
OutFile "${OUT}"
RequestExecutionLevel user
InstallDir "$LOCALAPPDATA\Programs\HonkDB"
SetCompressor /SOLID lzma
ShowInstDetails nevershow
ShowUninstDetails nevershow
BrandingText "honkdb.com"

VIProductVersion "${VERSION}.0"
VIFileVersion "${VERSION}.0"
VIAddVersionKey ProductName "${APP}"
VIAddVersionKey ProductVersion "${VERSION}"
VIAddVersionKey FileVersion "${VERSION}"
VIAddVersionKey FileDescription "${APP} installer"
VIAddVersionKey LegalCopyright "See LICENSE"

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_WELCOMEPAGE_TEXT "This installs the ${APP} app and the command honk, only for you. It needs no administrator.$\r$\n$\r$\nYour databases stay where they are. Make a copy of an important database before you open it with a new version.$\r$\n$\r$\nClose ${APP} before you continue."
!define MUI_FINISHPAGE_RUN "$INSTDIR\HonkDB.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Open ${APP}"
!define MUI_UNCONFIRMPAGE_TEXT_TOP "This removes the programs of ${APP}. Your databases stay, and so do your settings and saved connections in %APPDATA%\HonkDB, %LOCALAPPDATA%\HonkDB and %USERPROFILE%\.honk."

; Without the check mark, the installation does not go on. The app does not ask again after this page.
!define MUI_LICENSEPAGE_TEXT_TOP "You use ${APP} at your own risk. Scroll down to read all of it."
!define MUI_LICENSEPAGE_TEXT_BOTTOM "${APP} comes as is, without a warranty. Its author is not responsible for any damage or data loss, and you give up claims and legal action. If you do not agree, do not install it."
!define MUI_LICENSEPAGE_CHECKBOX
!define MUI_LICENSEPAGE_CHECKBOX_TEXT "I agree to the user agreement and the license"

!insertmacro MUI_PAGE_WELCOME
!define MUI_PAGE_HEADER_TEXT "User agreement"
!define MUI_PAGE_HEADER_SUBTEXT "Please read this before you install ${APP}."
!insertmacro MUI_PAGE_LICENSE "${AGREEMENT}"
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE English

; Windows does not let anybody write to a program that runs.
!macro StopIfOpen FILE
    ${If} ${FileExists} "$INSTDIR\${FILE}"
        ClearErrors
        FileOpen $0 "$INSTDIR\${FILE}" a
        ${If} ${Errors}
            MessageBox MB_OK|MB_ICONEXCLAMATION "${FILE} runs now, or it cannot be changed. Close ${APP}, and stop each program that uses honk, for example an agent or a server. Then start this again. Nothing changed." /SD IDOK
            SetErrorLevel 2
            Quit
        ${EndIf}
        FileClose $0
    ${EndIf}
!macroend

Function .onInit
    ${IfNot} ${AtLeastWin10}
    ${OrIfNot} ${RunningX64}
        MessageBox MB_OK|MB_ICONSTOP "${APP} needs Windows 10 or 11, 64 bit." /SD IDOK
        SetErrorLevel 2
        Quit
    ${EndIf}
    ; Always this folder, also with the option /D.
    StrCpy $INSTDIR "$LOCALAPPDATA\Programs\HonkDB"
    ; A folder without our program must be empty.
    ${If} ${FileExists} "$INSTDIR\*.*"
    ${AndIfNot} ${FileExists} "$INSTDIR\uninstall.exe"
        FindFirst $0 $1 "$INSTDIR\*.*"
        ${DoWhile} $1 != ""
            ${If} $1 != "."
            ${AndIf} $1 != ".."
                FindClose $0
                MessageBox MB_OK|MB_ICONSTOP "The folder $INSTDIR has files that are not from this installer. Move them to another place, and start this again. Nothing changed." /SD IDOK
                SetErrorLevel 2
                Quit
            ${EndIf}
            FindNext $0 $1
        ${Loop}
        FindClose $0
    ${EndIf}
FunctionEnd

Section
    !insertmacro StopIfOpen "HonkDB.exe"
    !insertmacro StopIfOpen "honk.exe"
    SetOverwrite on
    SetOutPath "$INSTDIR"
    ClearErrors
    ; First, so that a removal is possible after each error.
    WriteUninstaller "$INSTDIR\uninstall.exe"
    File "${FILES}/HonkDB.exe"
    File "${FILES}/honk.exe"
    File /oname=HonkDB.ico "${ICON}"
    File "${FILES}/AGREEMENT.txt"
    File "${FILES}/LICENSE"
    File "${FILES}/README.md"
    File "${FILES}/CHANGELOG.md"
    File "${FILES}/SECURITY.md"
    File "${FILES}/THIRD-PARTY.txt"
    CreateShortcut "$SMPROGRAMS\HonkDB.lnk" "$INSTDIR\HonkDB.exe" "" "$INSTDIR\HonkDB.ico"
    WriteRegStr HKCU "${KEY}" DisplayName "${APP}"
    WriteRegStr HKCU "${KEY}" DisplayVersion "${VERSION}"
    WriteRegStr HKCU "${KEY}" DisplayIcon '"$INSTDIR\HonkDB.ico"'
    WriteRegStr HKCU "${KEY}" Publisher "HonkDB"
    WriteRegStr HKCU "${KEY}" URLInfoAbout "https://honkdb.com"
    WriteRegStr HKCU "${KEY}" InstallLocation "$INSTDIR"
    WriteRegStr HKCU "${KEY}" UninstallString '"$INSTDIR\uninstall.exe"'
    WriteRegStr HKCU "${KEY}" QuietUninstallString '"$INSTDIR\uninstall.exe" /S'
    WriteRegDWORD HKCU "${KEY}" NoModify 1
    WriteRegDWORD HKCU "${KEY}" NoRepair 1
    SectionGetSize 0 $0
    WriteRegDWORD HKCU "${KEY}" EstimatedSize $0
    ${If} ${Errors}
        MessageBox MB_OK|MB_ICONSTOP "The installation is not complete. Start it again." /SD IDOK
        SetErrorLevel 2
        Quit
    ${EndIf}
SectionEnd

Function un.onInit
    ; Always this folder, also when somebody copied this program to another one, and with the option _?=.
    StrCpy $INSTDIR "$LOCALAPPDATA\Programs\HonkDB"
FunctionEnd

Section Uninstall
    !insertmacro StopIfOpen "HonkDB.exe"
    !insertmacro StopIfOpen "honk.exe"
    ; Only these names. Each other file and its folder stay.
    Delete "$INSTDIR\HonkDB.exe"
    Delete "$INSTDIR\honk.exe"
    ${If} ${FileExists} "$INSTDIR\HonkDB.exe"
    ${OrIf} ${FileExists} "$INSTDIR\honk.exe"
        ; This program and its entry in the list stay, so the person can start it again.
        MessageBox MB_OK|MB_ICONEXCLAMATION "Windows does not let this remove a program of ${APP}. Close all programs that use it, and start this again." /SD IDOK
        SetErrorLevel 2
        Quit
    ${EndIf}
    Delete "$SMPROGRAMS\HonkDB.lnk"
    Delete "$INSTDIR\HonkDB.ico"
    Delete "$INSTDIR\AGREEMENT.txt"
    Delete "$INSTDIR\LICENSE"
    Delete "$INSTDIR\README.md"
    Delete "$INSTDIR\CHANGELOG.md"
    Delete "$INSTDIR\SECURITY.md"
    Delete "$INSTDIR\THIRD-PARTY.txt"
    Delete "$INSTDIR\uninstall.exe"
    SetOutPath "$TEMP"
    ; Without /r, this removes only an empty folder.
    RMDir "$INSTDIR"
    DeleteRegKey HKCU "${KEY}"
SectionEnd
