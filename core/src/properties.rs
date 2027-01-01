//! server.properties에서 지정한 항목만 고치고 나머지 줄과 주석은 그대로 둔다.

pub fn set(content: &str, changes: &[(&str, String)]) -> String {
    let newline = if content.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = content.lines().map(str::to_owned).collect();
    for (key, value) in changes {
        let line = format!("{key}={}", escape(value));
        // 중복되면 마지막 값이 적용된다.
        match lines.iter().rposition(|l| key_of(l) == Some(key)) {
            Some(index) => lines[index] = line,
            None => lines.push(line),
        }
    }
    lines.join(newline) + newline
}

pub fn get<'a>(content: &'a str, key: &str) -> Option<&'a str> {
    let line = content.lines().rfind(|l| key_of(l) == Some(key))?;
    line.split_once('=').map(|(_, value)| value.trim())
}

/// 파일에 적힌 값에서 \uXXXX 같은 이스케이프를 푼다.
pub fn unescape(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    let mut units: Vec<u16> = Vec::new();
    let mut push = |c: char| units.extend_from_slice(c.encode_utf16(&mut [0; 2]));
    let mut i = 0;
    let mut pending = Vec::new();
    while i < chars.len() {
        if chars[i] != '\\' || i + 1 == chars.len() {
            push(chars[i]);
            i += 1;
            continue;
        }
        let hex = (chars[i + 1] == 'u').then(|| chars.get(i + 2..i + 6)).flatten();
        let code = hex.and_then(|h| u16::from_str_radix(&h.iter().collect::<String>(), 16).ok());
        if let Some(code) = code {
            pending.push(code);
            i += 6;
            // 이모지처럼 두 개로 나뉜 글자는 이어 붙여야 한 글자가 된다.
            if (0xD800..0xDC00).contains(&code) && chars.get(i..i + 2) == Some(&['\\', 'u']) {
                continue;
            }
            String::from_utf16_lossy(&pending).chars().for_each(&mut push);
            pending.clear();
        } else {
            push(match chars[i + 1] {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                c => c,
            });
            i += 2;
        }
    }
    String::from_utf16_lossy(&units)
}

fn key_of(line: &str) -> Option<&str> {
    let (key, _) = line.split_once('=')?;
    let key = key.trim();
    (!key.is_empty() && !key.starts_with('#')).then_some(key)
}

// 버전에 따라 파일 인코딩이 달라 비 ASCII 문자는 \uXXXX로 쓴다.
fn escape(value: &str) -> String {
    let mut out = String::new();
    for c in value.chars() {
        match c {
            '\\' => out.push_str(r"\\"),
            '\n' => out.push_str(r"\n"),
            '\r' => {}
            ' '..='~' => out.push(c),
            _ => c.encode_utf16(&mut [0; 2]).iter().for_each(|u| out.push_str(&format!("\\u{u:04X}"))),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_only_the_given_keys() {
        let before = "#주석\r\nmotd=old\r\n\r\ncustom = mine\r\n#motd=x\r\n";
        let after = set(before, &[("motd", "내 서버\\".into()), ("pvp", "false".into())]);
        assert_eq!(after, "#주석\r\nmotd=\\uB0B4 \\uC11C\\uBC84\\\\\r\n\r\ncustom = mine\r\n#motd=x\r\npvp=false\r\n");
        assert_eq!(get(&after, "custom"), Some("mine"));
        assert_eq!(get(&after, "missing"), None);
    }

    #[test]
    fn escapes_are_read_back() {
        assert_eq!(unescape(r"\uB0B4 \uC11C\uBC84\: 1"), "내 서버: 1"); // Java가 다시 저장한 모양
        assert_eq!(unescape(r"a\\b\"), r"a\b\");
        assert_eq!(unescape(r"\u12"), "u12");
        for text in ["촬영 🎬 서버", "a\\b\nc"] {
            assert_eq!(unescape(&escape(text)), text);
        }
    }
}
