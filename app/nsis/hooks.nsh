; 설치와 제거 코드는 Tauri의 틀을 쓰고, 앱이 켜져 있는지 확인하는 부분만 바꾼다.
; 이 훅은 그 확인 바로 앞에 들어가며, 설치 구역이 제거 구역보다 먼저 나온다.
!macro NSIS_HOOK_PREINSTALL
  !include "${TAURIDIR}\nsis\app-running.nsh"
!macroend
