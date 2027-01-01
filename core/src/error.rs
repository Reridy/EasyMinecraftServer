use std::{fmt, io};

use serde::Serialize;

pub type Result<T, E = Friendly> = std::result::Result<T, E>;

/// 사용자에게 그대로 보여 줄 수 있는 오류. 원인과 해결 방법을 함께 담는다.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Friendly {
    pub cause: String,
    pub fix: String,
}

impl Friendly {
    pub fn new(cause: impl Into<String>, fix: impl Into<String>) -> Self {
        Self { cause: cause.into(), fix: fix.into() }
    }

    pub fn unexpected(detail: impl fmt::Display) -> Self {
        Self::new(
            format!("예상하지 못한 오류가 났습니다: {detail}"),
            "다시 시도해도 같다면 이 문구를 개발자에게 알려 주세요.",
        )
    }
}

impl fmt::Display for Friendly {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}\n{}", self.cause, self.fix)
    }
}

impl std::error::Error for Friendly {}

impl From<reqwest::Error> for Friendly {
    fn from(_: reqwest::Error) -> Self {
        Self::new(
            "인터넷에서 필요한 파일이나 정보를 받지 못했습니다.",
            "인터넷 연결을 확인하고 잠시 뒤 다시 시도하세요. 계속되면 백신이나 방화벽이 막는지 확인하세요.",
        )
    }
}

impl From<io::Error> for Friendly {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::PermissionDenied => Self::new(
                "파일이나 폴더에 쓸 권한이 없습니다.",
                "백신이 막고 있는지, 다른 프로그램이 파일을 열고 있는지 확인하세요.",
            ),
            io::ErrorKind::StorageFull => {
                Self::new("디스크 공간이 부족합니다.", "최소 3GB의 빈 공간을 만든 뒤 다시 시도하세요.")
            }
            _ => Self::unexpected(e),
        }
    }
}

impl From<serde_json::Error> for Friendly {
    fn from(e: serde_json::Error) -> Self {
        Self::unexpected(e)
    }
}

impl From<tokio::task::JoinError> for Friendly {
    fn from(e: tokio::task::JoinError) -> Self {
        Self::unexpected(e)
    }
}
