//! 앱이 비정상 종료돼도 자식 프로세스가 남지 않게 Windows 작업 개체에 묶는다.

use tokio::process::{Child, Command};

/// 콘솔 창이 뜨지 않게 한다.
pub fn hide_window(command: &mut Command) {
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    #[cfg(not(windows))]
    let _ = command;
}

#[cfg(not(windows))]
pub fn attach(_: &Child) {}

#[cfg(windows)]
pub fn attach(child: &Child) {
    use std::sync::OnceLock;
    use windows::Win32::{Foundation::HANDLE, System::JobObjects::*};

    // 핸들을 일부러 닫지 않는다. 앱이 끝날 때 Windows가 닫으면서 자식을 정리한다.
    static JOB: OnceLock<Option<usize>> = OnceLock::new();
    let job = JOB.get_or_init(|| unsafe {
        let job = CreateJobObjectW(None, None).ok()?;
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&raw const info).cast(),
            size_of_val(&info) as u32,
        )
        .ok()?;
        Some(job.0 as usize)
    });
    if let (Some(job), Some(process)) = (job, child.raw_handle()) {
        let _ = unsafe { AssignProcessToJobObject(HANDLE(*job as _), HANDLE(process as _)) };
    }
}
