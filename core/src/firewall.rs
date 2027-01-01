//! 친구가 들어올 수 있게 Windows 방화벽에서 이 앱의 Java를 허용한다.

use std::path::Path;

use crate::Result;

#[cfg(not(windows))]
pub async fn allow(_java: &Path) -> Result<()> {
    Ok(())
}

/// 이미 허용돼 있으면 아무것도 하지 않는다. 아니면 관리자 권한을 묻는 창이 뜬다.
#[cfg(windows)]
pub async fn allow(java: &Path) -> Result<()> {
    use crate::Friendly;

    let program = java.to_string_lossy().replace('\'', "''");
    // 허용과 차단이 함께 있으면 차단이 이긴다. Windows가 처음에 띄우는 창을 닫으면 차단 규칙이 생긴다.
    let rules = format!(
        "$ErrorActionPreference='Stop';$java='{program}';\
         $rules=@(Get-NetFirewallApplicationFilter|Where-Object{{$_.Program -eq $java}}|Get-NetFirewallRule|Where-Object{{$_.Direction -eq 'Inbound'}});"
    );
    let check = format!(
        "{rules}$on=@($rules|Where-Object{{$_.Enabled -eq 'True'}});\
         if((Get-Service MpsSvc).Status -ne 'Running'){{exit 0}};\
         if(@($on|Where-Object{{$_.Action -eq 'Block'}}).Count){{exit 3}};\
         if(@($on|Where-Object{{$_.Action -eq 'Allow' -and $_.Profile -eq 'Any'}}).Count){{exit 0}};exit 3"
    );
    if powershell(&check).await? == Some(0) {
        return Ok(());
    }
    let change = format!(
        "{rules}$rules|Remove-NetFirewallRule;\
         New-NetFirewallRule -DisplayName 'EasyMinecraftServer' -Direction Inbound -Action Allow -Protocol TCP -Program $java|Out-Null"
    );
    let elevate = format!(
        "try{{$p=Start-Process -FilePath (Get-Process -Id $PID).Path -Verb RunAs -Wait -PassThru -WindowStyle Hidden \
         -ArgumentList '-NoProfile','-NonInteractive','-EncodedCommand','{}'}}catch{{exit 5}};exit $p.ExitCode",
        encode(&change)
    );
    match powershell(&elevate).await? {
        Some(0) => Ok(()),
        Some(5) => Err(Friendly::new(
            "Windows 방화벽에서 서버를 허용하지 않아 친구가 들어올 수 없습니다.",
            "친구 초대를 다시 누르고, 변경을 허용할지 묻는 창에서 '예'를 누르세요.",
        )),
        _ => Err(Friendly::new(
            "Windows 방화벽에 서버를 허용하지 못했습니다.",
            "회사나 학교에서 관리하는 PC라면 막혀 있을 수 있습니다. 개인 PC라면 다시 시도하세요.",
        )),
    }
}

#[cfg(windows)]
async fn powershell(script: &str) -> Result<Option<i32>> {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let mut command = tokio::process::Command::new(format!(r"{root}\System32\WindowsPowerShell\v1.0\powershell.exe"));
    command.args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &encode(script)]);
    command.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    command.kill_on_drop(true);
    crate::guard::hide_window(&mut command);
    Ok(command.status().await?.code())
}

/// PowerShell의 -EncodedCommand 형식(UTF-16LE의 base64). 따옴표와 한글 경로가 깨지지 않는다.
#[cfg(any(windows, test))]
fn encode(script: &str) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() { DIGITS[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn encodes_like_powershell() {
        assert_eq!(super::encode("dir"), "ZABpAHIA");
        assert_eq!(super::encode("a가"), "YQAArA==");
    }
}
