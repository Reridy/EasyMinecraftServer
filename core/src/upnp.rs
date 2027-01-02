//! 공유기에 부탁해(UPnP) 친구가 들어올 포트를 열고 닫는다.

use std::{
    collections::BTreeSet,
    fs,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::PathBuf,
    time::Duration,
};

use igd_next::{
    AddPortError,
    PortMappingProtocol::TCP,
    RemovePortError, SearchOptions,
    aio::{
        Gateway,
        tokio::{Tokio, search_gateway},
    },
};
use tokio::{net::UdpSocket, sync::Mutex, time::timeout};

use crate::{Friendly, Result, live_file};

/// 앱이 비정상 종료돼도 공유기가 스스로 닫게 하는 시간. 그 전에 `open`을 다시 불러 늘린다.
const LEASE_SECONDS: u32 = 60 * 60;
const SEARCH_TIMEOUT: Duration = Duration::from_secs(6);
const NAME: &str = "EasyMinecraftServer";

pub struct Upnp {
    file: PathBuf,
    /// 시험에서 가짜 공유기를 찾게 할 때만 쓴다.
    router: Option<SocketAddr>,
    opened: Mutex<Opened>,
}

struct Opened {
    /// 열었거나 여는 중인 포트. 비정상 종료 뒤에도 닫을 수 있게 파일에도 적는다.
    ports: BTreeSet<u16>,
    gateway: Option<Gateway<Tokio>>,
}

impl Upnp {
    pub fn new(file: PathBuf, router: Option<SocketAddr>) -> Self {
        let ports = fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { file, router, opened: Mutex::new(Opened { ports, gateway: None }) }
    }

    /// 포트를 열고 친구에게 보낼 주소를 돌려준다. 이미 열려 있으면 시간을 늘린다.
    /// 도중에 그만뒀다면 `close`를 불러야 한다.
    pub async fn open(&self, port: u16) -> Result<String> {
        let mut opened = self.opened.lock().await;
        let local = self.local_ip().await?;
        if is_public(local) {
            return Ok(address(local, port)); // 공유기 없이 인터넷에 바로 연결된 PC
        }
        let gateway = self.search(local).await?;
        let external = gateway.get_external_ip().await.map_err(|e| {
            Friendly::new(
                format!("공유기가 인터넷 주소를 알려 주지 않았습니다: {e}"),
                "공유기를 껐다 켠 뒤 다시 시도하세요.",
            )
        })?;
        if !is_public(external) {
            return Err(Friendly::new(
                "이 인터넷에서는 친구가 밖에서 들어올 수 없습니다. 공유기가 받은 주소가 공인 IP가 아닙니다.",
                "공유기가 두 대 연결돼 있으면 한 대를 허브(브리지) 모드로 바꾸세요. 한 대뿐이면 통신사에 공인 IP를 받을 수 있는지 문의하세요.",
            ));
        }
        let ours = !opened.ports.insert(port);
        self.save(&opened.ports)?;
        let target = SocketAddr::new(local, port);
        let mut result = add(&gateway, target).await;
        if ours && matches!(result, Err(AddPortError::PortInUse)) {
            // 내 PC의 내부 주소가 바뀌어, 전에 연 것과 부딪혔다.
            let _ = gateway.remove_port(TCP, port).await;
            result = add(&gateway, target).await;
        }
        if let Err(e) = result {
            if !ours {
                opened.ports.remove(&port);
                self.save(&opened.ports)?;
            }
            return Err(explain(e, port));
        }
        opened.gateway = Some(gateway);
        Ok(address(external, port))
    }

    /// 이 앱이 연 포트일 때만 닫는다. 닫지 못하면 기록에 남겨 다음에 앱을 켤 때 다시 닫는다.
    pub async fn close(&self, port: u16) {
        let mut opened = self.opened.lock().await;
        if opened.ports.contains(&port) {
            self.close_ports(&mut opened, &[port]).await;
        }
    }

    pub async fn close_all(&self) {
        let mut opened = self.opened.lock().await;
        let ports: Vec<u16> = opened.ports.iter().copied().collect();
        if !ports.is_empty() {
            self.close_ports(&mut opened, &ports).await;
        }
    }

    async fn close_ports(&self, opened: &mut Opened, ports: &[u16]) {
        if opened.gateway.is_none() {
            let Ok(local) = self.local_ip().await else { return };
            opened.gateway = self.search(local).await.ok();
        }
        let Some(gateway) = &opened.gateway else { return };
        for port in ports {
            if let Ok(()) | Err(RemovePortError::NoSuchPortMapping) = gateway.remove_port(TCP, *port).await {
                opened.ports.remove(port);
            }
        }
        let _ = self.save(&opened.ports);
    }

    fn save(&self, ports: &BTreeSet<u16>) -> Result<()> {
        if let Some(folder) = self.file.parent() {
            fs::create_dir_all(folder)?;
        }
        Ok(live_file::replace(&self.file, &serde_json::to_string(ports)?)?)
    }

    /// 인터넷으로 나갈 때 쓰는 이 PC의 주소. UDP의 connect는 경로만 고르고 아무것도 보내지 않는다.
    async fn local_ip(&self) -> Result<IpAddr> {
        let outside = self.router.unwrap_or(SocketAddr::from(([1, 1, 1, 1], 80)));
        let find = async {
            let socket = UdpSocket::bind("0.0.0.0:0").await?;
            socket.connect(outside).await?;
            socket.local_addr()
        };
        let found = find
            .await
            .map_err(|_| Friendly::new("인터넷에 연결돼 있지 않습니다.", "인터넷 연결을 확인하고 다시 시도하세요."))?;
        Ok(found.ip())
    }

    async fn search(&self, local: IpAddr) -> Result<Gateway<Tokio>> {
        let mut options = SearchOptions::default();
        options.bind_addr = SocketAddr::new(local, 0);
        options.timeout = Some(SEARCH_TIMEOUT);
        if let Some(router) = self.router {
            options.broadcast_address = router;
            options.allowed_gateway_ips = vec![router.ip()];
        }
        let found = timeout(SEARCH_TIMEOUT * 2, search_gateway(options)).await;
        found.ok().and_then(|r| r.ok()).ok_or_else(|| {
            Friendly::new(
                "포트를 열어 줄 공유기를 찾지 못했습니다.",
                "공유기 설정 화면에서 UPnP를 켠 뒤 다시 시도하세요. VPN을 쓰고 있다면 끄세요. 휴대폰 핫스팟이나 공용 와이파이에서는 되지 않습니다.",
            )
        })
    }
}

async fn add(gateway: &Gateway<Tokio>, target: SocketAddr) -> Result<(), AddPortError> {
    match gateway.add_port(TCP, target.port(), target, LEASE_SECONDS, NAME).await {
        // 시간을 정할 수 없는 공유기에서는 앱이 직접 닫을 때까지 열어 둔다.
        Err(AddPortError::OnlyPermanentLeasesSupported) => gateway.add_port(TCP, target.port(), target, 0, NAME).await,
        other => other,
    }
}

fn explain(error: AddPortError, port: u16) -> Friendly {
    match error {
        AddPortError::PortInUse => Friendly::new(
            format!("공유기에서 {port}번 포트를 다른 기기나 프로그램이 이미 쓰고 있습니다."),
            "서버를 끄고 설정에서 포트를 다른 숫자(예: 25570)로 바꾼 뒤 다시 시도하세요.",
        ),
        AddPortError::ActionNotAuthorized => Friendly::new(
            "공유기가 포트 열기를 거절했습니다.",
            "공유기 설정 화면에서 UPnP로 포트를 여는 것이 허용돼 있는지 확인하세요.",
        ),
        e => Friendly::new(
            format!("공유기가 포트를 열지 못했습니다: {e}"),
            "공유기를 껐다 켠 뒤 다시 시도하세요. 계속되면 공유기의 UPnP 설정을 확인하세요.",
        ),
    }
}

fn address(ip: IpAddr, port: u16) -> String {
    if port == 25565 { ip.to_string() } else { format!("{ip}:{port}") }
}

/// 밖에서 찾아올 수 있는 IPv4 주소인지.
fn is_public(ip: IpAddr) -> bool {
    let IpAddr::V4(ip) = ip else { return false };
    let [a, b, ..] = ip.octets();
    let shared_by_carrier = a == 100 && (64..128).contains(&b); // 통신사가 여러 집에 나눠 쓰는 주소(CGNAT)
    let unusable = a == 0 || a >= 224 || ip.octets()[..3] == [192, 0, 0];
    !(ip.is_private() || ip.is_loopback() || ip.is_link_local() || shared_by_carrier || unusable)
}

/// 서버 로그에서 접속한 사람의 IP를 가린다. 로그에는 `이름[/1.2.3.4:5678]`처럼 나온다.
pub fn hide_ips(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(slash) = rest.find('/') {
        let (before, after) = rest.split_at(slash + 1);
        out.push_str(before);
        let end = after.find(|c: char| !(c.is_ascii_hexdigit() || ".:[]%".contains(c))).unwrap_or(after.len());
        // 바로 뒤에 붙은 `]`는 주소가 아니라 이름 뒤 괄호일 수 있다.
        let found = (1..=end).rev().find(|&n| after[..n].parse::<SocketAddr>().is_ok());
        rest = match found {
            Some(n) if after[..n].parse::<SocketAddr>().is_ok_and(|a| a.ip() != IpAddr::from(Ipv4Addr::LOCALHOST)) => {
                out.push_str("IP 숨김");
                &after[n..]
            }
            _ => after,
        };
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicU8, Ordering::SeqCst},
    };

    use super::*;
    use crate::update::tests::{Server, serve};

    const WAN: &str = "urn:schemas-upnp-org:service:WANIPConnection:1";

    /// 포트 하나만 기억하는 가짜 공유기. `busy`번까지는 다른 기기가 쓰는 포트라고 답한다.
    async fn router(external: &'static str, permanent_only: bool, busy: u8) -> (Server, SocketAddr) {
        let busy = Arc::new(AtomicU8::new(busy));
        let web = serve(move |path, body| {
            let reply = |action: &str, inner: &str| {
                format!(r#"<?xml version="1.0"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><u:{action}Response xmlns:u="{WAN}">{inner}</u:{action}Response></s:Body></s:Envelope>"#)
            };
            let fault = |code: u16| {
                format!(r#"<?xml version="1.0"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><s:Fault><faultcode>s:Client</faultcode><faultstring>UPnPError</faultstring><detail><UPnPError xmlns="urn:schemas-upnp-org:control-1-0"><errorCode>{code}</errorCode><errorDescription>x</errorDescription></UPnPError></detail></s:Fault></s:Body></s:Envelope>"#)
            };
            match path {
                "/root.xml" => format!(r#"<?xml version="1.0"?><root xmlns="urn:schemas-upnp-org:device-1-0"><device><deviceType>urn:schemas-upnp-org:device:InternetGatewayDevice:1</deviceType><deviceList><device><deviceList><device><serviceList><service><serviceType>{WAN}</serviceType><controlURL>/control</controlURL><SCPDURL>/wan.xml</SCPDURL></service></serviceList></device></deviceList></device></deviceList></device></root>"#),
                "/wan.xml" => {
                    let action = |name: &str, args: &[&str]| {
                        let args: String = args.iter().map(|a| format!("<argument><name>{a}</name><direction>in</direction></argument>")).collect();
                        format!("<action><name>{name}</name><argumentList>{args}</argumentList></action>")
                    };
                    let key = ["NewRemoteHost", "NewExternalPort", "NewProtocol"];
                    let all = [&key[..], &["NewInternalPort", "NewInternalClient", "NewEnabled", "NewPortMappingDescription", "NewLeaseDuration"]].concat();
                    format!(r#"<?xml version="1.0"?><scpd xmlns="urn:schemas-upnp-org:service-1-0"><actionList>{}{}</actionList></scpd>"#, action("AddPortMapping", &all), action("DeletePortMapping", &key))
                }
                _ if body.contains("GetExternalIPAddress") => reply("GetExternalIPAddress", &format!("<NewExternalIPAddress>{external}</NewExternalIPAddress>")),
                _ if body.contains("DeletePortMapping") => reply("DeletePortMapping", ""),
                _ if permanent_only && !body.contains(">0</NewLeaseDuration>") => fault(725),
                _ if busy.try_update(SeqCst, SeqCst, |n| n.checked_sub(1)).is_ok() => fault(718),
                _ => reply("AddPortMapping", ""),
            }
            .into_bytes()
        })
        .await;
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let (at, url) = (socket.local_addr().unwrap(), web.url.clone());
        tokio::spawn(async move {
            let mut buffer = [0; 1500];
            while let Ok((_, from)) = socket.recv_from(&mut buffer).await {
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nST: urn:schemas-upnp-org:device:InternetGatewayDevice:1\r\nLOCATION: {url}/root.xml\r\n\r\n"
                );
                socket.send_to(reply.as_bytes(), from).await.unwrap();
            }
        });
        (web, at)
    }

    fn sent(web: &Server, action: &str) -> Vec<String> {
        web.calls().into_iter().map(|c| c.body).filter(|b| b.contains(&format!("u:{action}"))).collect()
    }

    #[tokio::test]
    async fn opens_for_an_hour_and_closes() {
        let (web, at) = router("203.0.113.7", false, 0).await;
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("app/open-ports.json");
        let upnp = Upnp::new(file.clone(), Some(at));
        upnp.close(25565).await;
        assert!(web.calls().is_empty(), "열지 않은 포트는 건드리지 않는다");
        assert_eq!(upnp.open(25565).await.unwrap(), "203.0.113.7");
        assert_eq!(upnp.open(25570).await.unwrap(), "203.0.113.7:25570");
        let add = &sent(&web, "AddPortMapping")[0];
        assert!(add.contains(">3600</NewLeaseDuration>") && add.contains(">127.0.0.1</NewInternalClient>"), "{add}");
        upnp.close(25565).await;
        assert_eq!(fs::read_to_string(&file).unwrap(), "[25570]");

        // 비정상 종료 뒤 다시 켠 앱이 남은 포트를 닫는다.
        drop(upnp);
        Upnp::new(file.clone(), Some(at)).close_all().await;
        assert!(sent(&web, "DeletePortMapping")[1].contains(">25570</NewExternalPort>"));
        assert_eq!(fs::read_to_string(&file).unwrap(), "[]");
    }

    #[tokio::test]
    async fn router_without_lease_support_is_opened_until_closed() {
        let (web, at) = router("203.0.113.7", true, 0).await;
        let temp = tempfile::tempdir().unwrap();
        Upnp::new(temp.path().join("p"), Some(at)).open(25565).await.unwrap();
        assert!(sent(&web, "AddPortMapping").last().unwrap().contains(">0</NewLeaseDuration>"));
    }

    #[tokio::test]
    async fn port_of_another_device_is_left_alone() {
        let (web, at) = router("203.0.113.7", false, 1).await;
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("p");
        let error = Upnp::new(file.clone(), Some(at)).open(25565).await.unwrap_err();
        assert!(error.cause.contains("이미 쓰고"), "{error}");
        assert!(sent(&web, "DeletePortMapping").is_empty());
        assert_eq!(fs::read_to_string(&file).unwrap(), "[]");

        // 내가 연 기록이 있으면 지우고 다시 연다.
        let (web, at) = router("203.0.113.7", false, 1).await;
        fs::write(&file, "[25565]").unwrap();
        Upnp::new(file, Some(at)).open(25565).await.unwrap();
        assert_eq!(sent(&web, "DeletePortMapping").len(), 1);
    }

    #[tokio::test]
    async fn shared_address_is_explained_and_nothing_is_opened() {
        let (web, at) = router("100.72.1.9", false, 0).await;
        let temp = tempfile::tempdir().unwrap();
        let error = Upnp::new(temp.path().join("p"), Some(at)).open(25565).await.unwrap_err();
        assert!(error.cause.contains("공인 IP"), "{error}");
        assert!(sent(&web, "AddPortMapping").is_empty());
    }

    #[test]
    fn public_addresses() {
        let public = |ip: &str| is_public(ip.parse().unwrap());
        assert!(["8.8.8.8", "100.63.0.1", "100.128.0.1", "172.32.0.1"].into_iter().all(public));
        assert!(
            !["0.0.0.0", "10.0.0.1", "100.64.0.1", "100.127.9.9", "169.254.1.1", "172.16.0.1", "192.168.0.1", "::1"]
                .into_iter()
                .any(public)
        );
    }

    #[test]
    fn player_ips_are_hidden() {
        let hidden = |line| hide_ips(line);
        assert_eq!(hidden("Steve[/203.0.113.9:5123] logged in"), "Steve[/IP 숨김] logged in");
        assert_eq!(hidden("Steve (/203.0.113.9:5123) lost connection"), "Steve (/IP 숨김) lost connection");
        assert_eq!(hidden("Steve[/[2001:db8:0:0:0:0:0:1]:5123] logged in"), "Steve[/IP 숨김] logged in");
        for same in ["Steve[/127.0.0.1:5123] logged in", "https://papermc.io/a/1.21.11", "한글 / 그대로", "/"] {
            assert_eq!(hidden(same), same);
        }
    }
}
