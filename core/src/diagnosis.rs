use crate::Friendly;

/// 서버 상태와 무관한, 명령 하나의 실패.
pub const UNKNOWN_PLAYER: &str = "That player does not exist";

const NO_MEMORY: (&str, &str) = (
    "PC에 서버가 쓸 메모리가 부족합니다.",
    "다른 프로그램을 끄거나, 서버 목록에서 우클릭한 뒤 설정에서 메모리를 줄이세요.",
);

const KNOWN: [(&str, (&str, &str)); 7] = [
    (
        "FAILED TO BIND TO PORT",
        (
            "다른 프로그램이나 서버가 같은 포트를 쓰고 있습니다.",
            "이미 켜진 마인크래프트 서버를 끄거나, 서버 목록에서 우클릭한 뒤 설정에서 포트를 바꾸세요.",
        ),
    ),
    ("Could not reserve enough space", NO_MEMORY),
    ("There is insufficient memory for the Java Runtime", NO_MEMORY),
    (
        "java.lang.OutOfMemoryError",
        (
            "서버에 정해 준 메모리를 모두 썼습니다.",
            "플러그인과 인원을 줄이거나, 서버 목록에서 우클릭한 뒤 설정에서 메모리를 늘리세요.",
        ),
    ),
    (
        "session.lock: already locked",
        (
            "이 월드를 다른 서버 프로세스가 이미 쓰고 있습니다.",
            "작업 관리자에서 남아 있는 Java 프로세스를 끄거나 PC를 다시 시작하세요.",
        ),
    ),
    (
        "UnsupportedClassVersionError",
        ("서버 버전에 맞지 않는 Java로 실행했습니다.", "서버를 새로 만들거나 이 문구를 개발자에게 알려 주세요."),
    ),
    (
        UNKNOWN_PLAYER,
        (
            "그 닉네임의 마인크래프트 계정을 찾지 못했습니다.",
            "자바 에디션 닉네임의 철자를 확인하세요. 철자가 맞다면 모장 계정 서비스 장애일 수 있으니 잠시 뒤 다시 추가하세요.",
        ),
    ),
];

/// 서버 콘솔의 알려진 오류를 한국어 원인과 해결 방법으로 바꾼다.
pub fn explain(line: &str) -> Option<Friendly> {
    // 채팅(<이름> 내용)에 적힌 문구를 서버 오류로 오해하지 않는다.
    if line.contains("]: <") || line.contains("[Not Secure]") {
        return None;
    }
    let (_, (cause, fix)) = KNOWN.iter().find(|(text, _)| line.contains(text))?;
    Some(Friendly::new(*cause, *fix))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_errors_are_explained_in_korean() {
        let cause = |line| explain(line).map(|p| p.cause).unwrap_or_default();
        assert!(cause("[10:00:00 ERROR]: **** FAILED TO BIND TO PORT!").contains("포트"));
        assert!(cause("Error occurred during initialization of VM: Could not reserve enough space").contains("메모리"));
        assert_eq!(cause("[10:00:00 INFO]: <Steve> java.lang.OutOfMemoryError"), "");
        assert_eq!(cause("[10:00:00 INFO]: Done (3.2s)!"), "");
    }
}
