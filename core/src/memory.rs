/// 전체 메모리와 지금 쓸 수 있는 메모리(MB).
#[derive(Clone, Copy, Debug)]
pub struct Memory {
    pub total: u64,
    pub available: u64,
}

#[cfg(windows)]
pub fn read() -> Option<Memory> {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    Some(Memory { total: status.ullTotalPhys >> 20, available: status.ullAvailPhys >> 20 })
}

#[cfg(not(windows))]
pub fn read() -> Option<Memory> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let value = |key: &str| {
        let line = text.lines().find(|l| l.starts_with(key))?;
        Some(line.split_whitespace().nth(1)?.parse::<u64>().ok()? / 1024)
    };
    Some(Memory { total: value("MemTotal:")?, available: value("MemAvailable:")? })
}

pub fn recommended_mb(total_mb: u64) -> u32 {
    match total_mb {
        15000.. => 4096,
        7500.. => 3072,
        _ => 2048,
    }
}
