; 설치와 제거 코드는 Tauri의 틀을 쓰고, 앱이 켜져 있는지 확인하는 부분만 바꾼다.
; 이 훅은 그 확인 바로 앞에 들어가며, 설치 구역이 제거 구역보다 먼저 나온다.
!macro NSIS_HOOK_PREINSTALL
  !include "${TAURIDIR}\nsis\app-running.nsh"
  ; 업데이트할 때는 바로 가기를 만들지 않지만, 이름이 바뀌면 전 바로 가기가 지워지므로 새로 만든다.
  ReadRegStr $R0 SHCTX "Software\Microsoft\Windows\CurrentVersion\Uninstall\Easy Minecraft Server" "UninstallString"
  ${If} $R0 != ""
    StrCpy $UpdateMode 0
  ${EndIf}
!macroend

; 0.2.0까지의 이름으로 설치한 앱이 있으면 새 이름으로 설치한 뒤 지운다. 서버와 월드는 다른 폴더라 그대로다.
!macro NSIS_HOOK_POSTINSTALL
  ReadRegStr $R0 SHCTX "Software\Microsoft\Windows\CurrentVersion\Uninstall\Easy Minecraft Server" "UninstallString"
  ${If} $R0 != ""
    StrCpy $R0 $R0 -1 1
    ${GetParent} $R0 $R1
    ; `_?=`가 있어야 끝날 때까지 기다린다. 대신 제거 프로그램 자신은 남아서 따로 지운다.
    ExecWait '"$R0" /S _?=$R1' $R2
    ${If} $R2 = 0
      Delete "$R0"
      RMDir "$R1"
    ${EndIf}
  ${EndIf}
!macroend
