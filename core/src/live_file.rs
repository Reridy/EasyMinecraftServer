use std::{fs, io, path::Path, thread, time::Duration};

/// 서버가 동시에 쓰고 있을 수 있는 파일을 읽는다.
///
/// Rust는 Windows에서도 다른 프로세스의 쓰기를 막지 않고 연다. 쓰는 도중이라 열 수 없거나
/// 내용이 덜 쓰였으면(`parse`가 None) 잠깐 뒤 다시 읽는다. 파일이 없거나 끝내 못 읽으면 오류.
pub fn read<T>(path: &Path, mut parse: impl FnMut(&str) -> Option<T>) -> io::Result<T> {
    let mut last = io::Error::from(io::ErrorKind::InvalidData);
    for attempt in 0..10 {
        if attempt > 0 {
            thread::sleep(Duration::from_millis(50));
        }
        match fs::read(path) {
            Ok(bytes) => {
                let text = String::from_utf8_lossy(&bytes);
                // 메모장이 붙이는 BOM은 내용이 아니다.
                if let Some(value) = parse(text.trim_start_matches('\u{feff}')) {
                    return Ok(value);
                }
                last = io::ErrorKind::InvalidData.into();
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(e),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// 없으면 빈 문자열.
pub fn read_text(path: &Path) -> io::Result<String> {
    match read(path, |text| Some(text.to_owned())) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        other => other,
    }
}

/// 쓰다가 멈춰도 원래 파일이 망가지지 않게 임시 파일로 쓴 뒤 바꿔 넣는다.
pub fn replace(path: &Path, content: &str) -> io::Result<()> {
    let mut temp = path.as_os_str().to_owned();
    temp.push(".tmp");
    fs::write(&temp, content)?;
    retry(|| fs::rename(&temp, path))
}

/// 백신 등이 방금 만든 파일을 잠깐 잡고 있으면 조금 뒤 다시 한다.
pub fn retry(mut action: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    for _ in 0..10 {
        match action() {
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => thread::sleep(Duration::from_millis(200)),
            other => return other,
        }
    }
    action()
}
