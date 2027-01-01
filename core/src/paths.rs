use std::path::PathBuf;

/// 서버, Java, playit을 두는 곳. C#판과 같은 위치라 전에 만든 서버를 그대로 쓴다.
#[derive(Clone, Debug)]
pub struct Paths {
    pub root: PathBuf,
}

impl Paths {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn from_env() -> Self {
        // 시험이 실제 서버 폴더를 건드리지 않게 위치를 바꿀 수 있다.
        if let Some(root) = std::env::var_os("EASYSERVER_HOME") {
            return Self::new(root);
        }
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share"));
        Self::new(base.join("EasyMinecraftServer"))
    }

    pub fn servers(&self) -> PathBuf {
        self.root.join("servers")
    }
    pub fn java(&self) -> PathBuf {
        self.root.join("java")
    }
    pub fn playit(&self) -> PathBuf {
        self.root.join("playit")
    }
}
