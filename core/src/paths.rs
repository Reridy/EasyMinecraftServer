use std::path::PathBuf;

/// 서버와 Java를 두는 곳. C#판과 같은 위치라 전에 만든 서버를 그대로 쓴다.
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
        // 앱의 전 이름이다. 만들어 둔 서버를 옮기지 않으려고 그대로 쓴다.
        Self::new(base.join("EasyMinecraftServer"))
    }

    pub fn servers(&self) -> PathBuf {
        self.root.join("servers")
    }
    pub fn java(&self) -> PathBuf {
        self.root.join("java")
    }
    /// 서버 폴더 밖에 두어야 복제할 때 함께 복사되지 않는다.
    pub fn backups(&self) -> PathBuf {
        self.root.join("backups")
    }
    /// 공유기에 열어 둔 포트의 기록.
    pub fn open_ports(&self) -> PathBuf {
        self.root.join("open-ports.json")
    }
}
