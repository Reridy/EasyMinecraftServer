; Tauri의 확인은 앱 파일을 읽는 모든 프로그램을 앱으로 여긴다. 그래서 앱이 꺼져 있어도 백신이나
; Windows 서비스가 파일을 열고 있으면 "닫을 권한이 부족합니다"라며 그만둔다.
; 앱이 정말 켜져 있으면 월드를 저장하지 않고 강제로 끈다. (tauri-apps/tauri#16809)
;
; 여기서는 앱이 켜져 있는 동안 갖고 있는 이름표(tauri-plugin-single-instance의 뮤텍스)로 확인하고,
; 강제로 끄지 않는다. 사용자가 창을 닫으면 앱이 서버를 저장하고 끈다.
!macroundef CheckIfAppIsRunning
!macro CheckIfAppIsRunning executablePath productName
  StrCpy $1 0
  ${Do}
    System::Call 'kernel32::OpenMutexW(i 0x100000, i 0, w "${BUNDLEID}-sim") p .r0 ?e'
    Pop $2
    ${If} $0 P<> 0
      System::Call 'kernel32::CloseHandle(p r0)'
    ${ElseIf} $2 <> 5 ; 관리자 권한으로 켠 앱이면 열지는 못하고 5(거부)가 나온다.
      ${ExitDo}
    ${EndIf}
    ${If} $LANGUAGE = 1042
      StrCpy $3 "${productName}이(가) 켜져 있습니다. 앱 창을 닫고 서버가 저장되고 꺼질 때까지 기다린 뒤 다시 시도하세요."
    ${Else}
      StrCpy $3 "${productName} is running. Close its window, wait until your servers are saved and stopped, then try again."
    ${EndIf}
    ${If} ${Silent}
    ${OrIf} $PassiveMode = 1
      ; 앱이 업데이트를 시작하고 스스로 꺼지는 중이다.
      ${If} $1 >= 60
        Abort $3
      ${EndIf}
      Sleep 500
      IntOp $1 $1 + 1
    ${ElseIf} ${Cmd} `MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION $3 IDCANCEL`
      Abort $3
    ${EndIf}
  ${Loop}

  ; 방금 꺼진 앱이나 백신이 파일을 놓을 때까지 잠깐 기다린다. 여기서 그만두면 바뀐 것이 없다.
  StrCpy $1 0
  ${DoWhile} ${FileExists} "${executablePath}"
    ClearErrors
    !ifdef __UNINSTALL__
      Delete "${executablePath}"
    !else
      FileOpen $0 "${executablePath}" a
      ${IfNot} ${Errors}
        FileClose $0
        ${ExitDo}
      ${EndIf}
    !endif
    ${If} $1 >= 30
      ${If} $LANGUAGE = 1042
        Abort "백신 같은 다른 프로그램이 앱 파일을 쓰고 있어 바꿀 수 없습니다. 잠시 뒤 다시 시도하고, 계속되면 PC를 다시 시작하세요."
      ${Else}
        Abort "Another program, such as an antivirus, is using the app file. Try again later, or restart your PC."
      ${EndIf}
    ${EndIf}
    ${If} ${FileExists} "${executablePath}"
      Sleep 500
    ${EndIf}
    IntOp $1 $1 + 1
  ${Loop}
  ClearErrors
!macroend
