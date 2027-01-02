!macro NSIS_HOOK_POSTINSTALL
  ; Migrate legacy v0.1.0 DesktopPokemonPet shortcuts, binaries, autostart, and Uninstall entry.
  ; Never use RMDir /r on the legacy directory so unmigrated v0.1.0 user data stays intact.
  ClearErrors
  ReadRegStr $R0 HKCU "${WINDOWSUNINSTKEY}\DesktopPokemonPet" "InstallLocation"
  ${If} $R0 != ""
    StrCpy $R1 $R0 1
    ${If} $R1 == '"'
      StrCpy $R0 $R0 "" 1
    ${EndIf}
    StrCpy $R1 $R0 1 -1
    ${If} $R1 == '"'
      StrCpy $R0 $R0 -1
    ${EndIf}
  ${EndIf}
  ${If} $R0 == ""
    StrCpy $R0 "$LOCALAPPDATA\DesktopPokemonPet"
  ${EndIf}

  StrCpy $R2 "0"
  ${If} ${FileExists} "$DESKTOP\DesktopPokemonPet.lnk"
    !insertmacro UnpinShortcut "$DESKTOP\DesktopPokemonPet.lnk"
    Delete "$DESKTOP\DesktopPokemonPet.lnk"
    StrCpy $R2 "1"
  ${EndIf}
  ${If} ${FileExists} "$SMPROGRAMS\DesktopPokemonPet\DesktopPokemonPet.lnk"
    !insertmacro UnpinShortcut "$SMPROGRAMS\DesktopPokemonPet\DesktopPokemonPet.lnk"
    Delete "$SMPROGRAMS\DesktopPokemonPet\DesktopPokemonPet.lnk"
    RMDir "$SMPROGRAMS\DesktopPokemonPet"
  ${EndIf}
  ${If} ${FileExists} "$SMPROGRAMS\DesktopPokemonPet.lnk"
    !insertmacro UnpinShortcut "$SMPROGRAMS\DesktopPokemonPet.lnk"
    Delete "$SMPROGRAMS\DesktopPokemonPet.lnk"
  ${EndIf}

  ${If} $NoShortcutMode <> 1
    ${If} $R2 == "1"
    ${AndIfNot} ${FileExists} "$DESKTOP\${PRODUCTNAME}.lnk"
      CreateShortcut "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
      !insertmacro SetLnkAppUserModelId "$DESKTOP\${PRODUCTNAME}.lnk"
    ${EndIf}
    ${IfNot} ${FileExists} "$SMPROGRAMS\${PRODUCTNAME}.lnk"
    ${AndIfNot} ${FileExists} "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk"
      CreateShortcut "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
      !insertmacro SetLnkAppUserModelId "$SMPROGRAMS\${PRODUCTNAME}.lnk"
    ${EndIf}
  ${EndIf}

  ${If} $R0 != ""
  ${AndIf} $R0 != $INSTDIR
    ${If} ${FileExists} "$R0\DesktopPokemonPet.exe"
      !insertmacro CheckIfAppIsRunning "$R0\DesktopPokemonPet.exe" "DesktopPokemonPet"
      Delete "$R0\DesktopPokemonPet.exe"
    ${EndIf}
    ${If} ${FileExists} "$R0\uninstall.exe"
      Delete "$R0\uninstall.exe"
    ${EndIf}
    RMDir "$R0"
  ${EndIf}

  ClearErrors
  ReadRegStr $R1 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "DesktopPokemonPet"
  ${IfNot} ${Errors}
    ClearErrors
    ReadRegStr $R2 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}"
    ${If} $R2 == ""
      WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}" '"$INSTDIR\${MAINBINARYNAME}.exe"'
    ${EndIf}
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "DesktopPokemonPet"
  ${EndIf}

  DeleteRegKey HKCU "${WINDOWSUNINSTKEY}\DesktopPokemonPet"
  DeleteRegKey HKCU "Software\DesktopPokemonPet\DesktopPokemonPet"
  DeleteRegKey /ifempty HKCU "Software\DesktopPokemonPet"
  ClearErrors
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --uninstall-purge-credentials'
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}"
    ${If} $DeleteAppDataCheckboxState = 1
      SetShellVarContext current
      RMDir /r "$LOCALAPPDATA\DesktopPokemon"
    ${EndIf}
  ${EndIf}
!macroend
