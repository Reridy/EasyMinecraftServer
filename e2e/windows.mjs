// 설치한 진짜 앱을 Windows에서 켜고, 사람이 누르는 것처럼 WebView2 화면을 조작한다.
// 앱 데이터와 설치 위치를 실제로 쓰므로 CI의 일회용 PC에서만 돌린다.
// 사용: node e2e/windows.mjs <설치 파일> <더 높은 버전의 설치 파일> <그 버전> <스크린샷 폴더> <0.2.0 설치 파일>
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { createSocket } from "node:dgram";
import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

import { chromium } from "playwright-core";

assert.equal(process.env.GITHUB_ACTIONS, "true", "CI에서만 돌립니다.");
const [installer, newer, newVersion, shots, old] = process.argv.slice(2);
const data = join(process.env.LOCALAPPDATA, "EasyMinecraftServer");
const exe = join(process.env.LOCALAPPDATA, "ServerNook", "ServerNook.exe");
mkdirSync(shots, { recursive: true });

const powershell = (script) => execFileSync("powershell", ["-NoProfile", "-Command", script], { encoding: "utf8" }).trim();
const processes = (name) => Number(powershell(`@(Get-Process ${name} -ErrorAction SilentlyContinue).Count`));
const log = (text) => console.log(`✓ ${text}`);

async function until(what, check, seconds = 60) {
  for (const end = Date.now() + seconds * 1000; Date.now() < end; await sleep(500)) if (await check()) return;
  throw new Error(`시간 초과: ${what}`);
}

// GitHub 릴리스를 흉내 낸다.
const file = readFileSync(newer);
const fake = createServer((request, response) => {
  if (request.url === "/repo/asset") return response.end(file);
  const digest = `sha256:${createHash("sha256").update(file).digest("hex")}`;
  const assets = [{ name: "ServerNook-setup.exe", url: `${repo}/asset`, digest }];
  response.end(JSON.stringify({ tag_name: `v${newVersion}`, body: "- 시험용 새 버전", assets }));
});
await new Promise((ready) => fake.listen(0, "127.0.0.1", ready));
const repo = `http://127.0.0.1:${fake.address().port}/repo`;

// UPnP 공유기를 흉내 낸다. 앱이 연 포트를 기억한다.
const wan = "urn:schemas-upnp-org:service:WANIPConnection:1";
const ports = new Map();
const action = (name, ...args) =>
  `<action><name>${name}</name><argumentList>${args.map((a) => `<argument><name>${a}</name><direction>in</direction></argument>`).join("")}</argumentList></action>`;
const key = ["NewRemoteHost", "NewExternalPort", "NewProtocol"];
const mapping = ["NewInternalPort", "NewInternalClient", "NewEnabled", "NewPortMappingDescription", "NewLeaseDuration"];
const router = createServer(async (request, response) => {
  if (request.url === "/root.xml") {
    const service = `<service><serviceType>${wan}</serviceType><controlURL>/control</controlURL><SCPDURL>/wan.xml</SCPDURL></service>`;
    return response.end(`<?xml version="1.0"?><root xmlns="urn:schemas-upnp-org:device-1-0"><device><serviceList>${service}</serviceList></device></root>`);
  }
  if (request.url === "/wan.xml") {
    const actions = action("AddPortMapping", ...key, ...mapping) + action("DeletePortMapping", ...key);
    return response.end(`<?xml version="1.0"?><scpd xmlns="urn:schemas-upnp-org:service-1-0"><actionList>${actions}</actionList></scpd>`);
  }
  let body = "";
  for await (const chunk of request) body += chunk;
  const name = request.headers.soapaction.match(/#(\w+)/)[1];
  const port = body.match(/>(\d+)<\/NewExternalPort>/)?.[1];
  if (name === "AddPortMapping") ports.set(port, body.match(/>(\d+)<\/NewLeaseDuration>/)[1]);
  if (name === "DeletePortMapping") ports.delete(port);
  const ip = "<NewExternalIPAddress>203.0.113.7</NewExternalIPAddress>";
  response.end(`<?xml version="1.0"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><u:${name}Response xmlns:u="${wan}">${name === "GetExternalIPAddress" ? ip : ""}</u:${name}Response></s:Body></s:Envelope>`);
});
await new Promise((ready) => router.listen(0, "127.0.0.1", ready));
const search = createSocket("udp4");
search.on("message", (_, from) =>
  search.send(`HTTP/1.1 200 OK\r\nLOCATION: http://127.0.0.1:${router.address().port}/root.xml\r\n\r\n`, from.port, from.address),
);
await new Promise((ready) => search.bind(0, "127.0.0.1", ready));

/** 화면에 연결하지 못하면 바탕 화면과 프로세스 목록을 남긴다. */
function explainNoScreen(app, problem) {
  console.log("연결 오류:", problem?.message, "\n앱 종료 코드:", app.exitCode);
  const names = "msedgewebview2.exe|ServerNook.exe";
  console.log(powershell(`Get-CimInstance Win32_Process | ? Name -match '${names}' | % { $_.CommandLine }`));
  const image = join(process.cwd(), shots, "desktop.png");
  powershell(`Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $i = New-Object Drawing.Bitmap $b.Width, $b.Height
    [Drawing.Graphics]::FromImage($i).CopyFromScreen(0, 0, 0, 0, $i.Size)
    $i.Save('${image}')`);
}

async function open(port) {
  // 관리자 권한으로 도는 CI에서는 WebView2가 환경 변수를 무시하므로 정책 레지스트리로 조작용 포트를 연다.
  const policy = "HKLM\\Software\\Policies\\Microsoft\\Edge\\WebView2\\AdditionalBrowserArguments";
  execFileSync("reg", ["add", policy, "/v", "ServerNook.exe", "/d", `--remote-debugging-port=${port}`, "/f"]);
  const env = { ...process.env, EASYSERVER_UPDATE_REPO: repo, EASYSERVER_UPNP_ROUTER: `127.0.0.1:${search.address().port}` };
  const app = spawn(exe, { env, stdio: "ignore" });
  let browser, problem;
  const connect = async () => {
    const failed = (error) => void (problem = error);
    browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, { timeout: 10_000 }).catch(failed);
    return browser;
  };
  await until("앱 화면", connect).catch((error) => {
    explainNoScreen(app, problem);
    throw error;
  });
  await until("앱 페이지", () => browser.contexts()[0]?.pages().length > 0);
  const page = browser.contexts()[0].pages()[0];
  page.setDefaultTimeout(20_000);
  await page.waitForSelector("aside");
  return { app, browser, page };
}

// 이름이 바뀌기 전의 0.2.0이 하는 것과 같은 방법으로 업데이트하면 전 앱이 남지 않는다
const oldExe = join(process.env.LOCALAPPDATA, "Easy Minecraft Server", "EasyMinecraftServer.exe");
const shortcut = (name) => existsSync(join(process.env.APPDATA, "Microsoft", "Windows", "Start Menu", "Programs", `${name}.lnk`));
const registered = (name) => powershell(`Test-Path 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\${name}'`) === "True";
execFileSync(old, ["/S"]);
assert.ok(existsSync(oldExe) && shortcut("Easy Minecraft Server") && registered("Easy Minecraft Server"), "0.2.0 설치 안 됨");
execFileSync(installer, ["/P", "/UPDATE"]);
assert.ok(existsSync(exe), "설치된 exe 없음");
assert.ok(!existsSync(join(oldExe, "..")), "전 앱의 폴더가 남음");
assert.ok(!shortcut("Easy Minecraft Server") && !registered("Easy Minecraft Server"), "전 앱의 바로 가기나 등록이 남음");
assert.ok(shortcut("ServerNook") && registered("ServerNook"), "새 바로 가기나 등록이 없음");
log("0.2.0에서 업데이트");

// 백신처럼 끌 수 없는 다른 프로그램이 앱 파일을 열고 있어도 제거와 재설치가 된다
const uninstall = () => execFileSync(join(process.env.LOCALAPPDATA, "ServerNook", "uninstall.exe"), ["/S"]);
const held = join(process.env.RUNNER_TEMP, "held");
const hold = `$f = [IO.File]::Open('${exe}', 'Open', 'Read', 'ReadWrite, Delete'); Set-Content '${held}' $PID; Start-Sleep 600`;
powershell(`$a = New-ScheduledTaskAction -Execute powershell -Argument '-NoProfile -EncodedCommand ${Buffer.from(hold, "utf16le").toString("base64")}'
  Register-ScheduledTask hold -Action $a -User SYSTEM -RunLevel Highest | Start-ScheduledTask`);
await until("다른 프로그램이 앱 파일을 엶", () => existsSync(held), 30);
execFileSync(installer, ["/S"]);
uninstall();
await until("다른 프로그램이 파일을 연 채로 제거", () => !existsSync(exe), 30);
assert.ok(powershell(`(Get-Process -Id ${readFileSync(held, "utf8").trim()}).Id`), "다른 프로그램을 꺼 버림");
powershell("Stop-ScheduledTask hold; Unregister-ScheduledTask hold -Confirm:$false");
await sleep(2000);
execFileSync(installer, ["/S"]);
assert.ok(existsSync(exe), "다시 설치한 exe 없음");
log("다른 프로그램이 앱 파일을 열고 있어도 제거와 설치");

let { app, browser, page } = await open(9222);
const shot = (name) => page.screenshot({ path: join(shots, `${name}.png`) });
const item = (name) => page.getByRole("option", { name });
const menu = async (name, command) => {
  await item(name).click({ button: "right" });
  await page.getByRole("menuitem", { name: command }).click();
};
const state = (text, seconds) => until(text, async () => (await page.textContent(".state")) === text, seconds);

try {
  // 서버 만들기
  await page.getByLabel("내 마인크래프트 닉네임").fill("jeb_");
  await until("버전 목록", async () => (await page.locator("select option").count()) > 0);
  await page.getByLabel("서버 메모리 (GB)").fill("2");
  await page.getByRole("button", { name: "서버 만들기" }).click();
  await page.getByText("EULA에 동의하지 않았습니다").waitFor();
  await page.getByLabel("EULA를 읽었고").check();
  await shot("create");
  await page.getByRole("button", { name: "서버 만들기" }).click();
  await item("내 서버").waitFor({ timeout: 300_000 });
  log("서버 만들기");

  // 켜면 로그가 화면에 실제로 보인다
  await page.getByRole("button", { name: "시작" }).click();
  await state("실행 중", 240);
  const done = page.locator(".console div", { hasText: "]: Done (" });
  await done.waitFor();
  const gap = await page.locator(".console").evaluate((c) => c.scrollHeight - c.scrollTop - c.clientHeight);
  assert.ok(gap <= 2, `콘솔이 마지막 줄을 따라가지 않음: ${gap}`);
  await page.getByLabel("서버 명령").fill("say 안녕하세요 <b>확인</b>");
  await page.keyboard.press("Enter");
  await page.locator(".console div", { hasText: "안녕하세요 <b>확인</b>" }).waitFor();
  assert.equal(await page.getByLabel("내 PC 주소").inputValue(), "localhost");
  await shot("running");
  log("실행, 로그 표시, 한글 명령");

  // 친구 초대: 공유기에서 포트를 열고, 방화벽을 허용하고, 주소는 가린다
  await page.getByRole("button", { name: "친구 초대" }).click();
  const friend = page.getByLabel("친구용 주소");
  await friend.waitFor({ timeout: 90_000 });
  assert.deepEqual([...ports], [["25565", "3600"]]);
  assert.ok(!(await page.evaluate(() => document.body.innerHTML + [...document.querySelectorAll("input")].map((i) => i.value))).includes("203.0.113.7"));
  await shot("invited");
  await page.getByRole("button", { name: "보기" }).click();
  assert.equal(await friend.inputValue(), "203.0.113.7");
  await page.getByRole("button", { name: "숨기기" }).click();
  assert.notEqual(await friend.inputValue(), "203.0.113.7");
  const java = powershell("(Get-Process java).Path");
  const rules = JSON.parse(
    powershell(`ConvertTo-Json @(Get-NetFirewallApplicationFilter | ? Program -eq '${java}' | Get-NetFirewallRule | % { "$($_.Direction) $($_.Action) $($_.Enabled) $($_.Profile)" })`),
  );
  assert.deepEqual(rules, ["Inbound Allow True Any"]);
  log("친구 초대: 포트 열기, 방화벽 허용, 주소 가리기");

  // 켜진 채로 백업하고, 바꾼 뒤 되돌리고 다시 켠다
  const command = async (text, result) => {
    await page.getByLabel("서버 명령").fill(text);
    await page.keyboard.press("Enter");
    await page.locator(".console div", { hasText: result }).last().waitFor();
  };
  const rows = page.locator(".backups li");
  const openBackups = async () => {
    await page.getByRole("button", { name: "백업", exact: true }).click();
    await page.getByRole("button", { name: "지금 백업" }).waitFor();
  };
  const closePanel = () => page.getByRole("button", { name: "닫기" }).click();
  await command("forceload add 0 0", "Marked chunk");
  await command("setblock 0 100 0 minecraft:gold_block", "Changed the block");
  await openBackups();
  await rows.filter({ hasText: "자동" }).waitFor();
  await until("백업 준비", () => page.getByRole("button", { name: "지금 백업" }).isEnabled());
  await page.getByLabel("백업 이름").fill("보스전 직전");
  await page.getByRole("button", { name: "지금 백업" }).click();
  await rows.filter({ hasText: "보스전 직전" }).waitFor({ timeout: 90_000 });
  assert.equal(await page.locator("dialog .error").count(), 0);
  await shot("backups");
  await closePanel();
  await state("실행 중", 1);
  await command("setblock 0 100 0 minecraft:air", "Changed the block");
  await openBackups();
  await rows.filter({ hasText: "보스전 직전" }).getByRole("button", { name: "되돌리기" }).click();
  await page.getByText("이 시각 뒤에 지은 것과 얻은 아이템이 사라집니다").waitFor();
  assert.equal(await page.evaluate(() => document.activeElement.textContent), "취소");
  await shot("restore");
  await page.getByRole("button", { name: "되돌리고 다시 켜기" }).click();
  await until("서버가 꺼짐", async () => (await page.textContent(".state")) !== "실행 중");
  await state("실행 중", 240);
  await command("execute if block 0 100 0 minecraft:gold_block run say GOLD_IS_BACK", "] GOLD_IS_BACK");
  await friend.waitFor({ timeout: 90_000 });
  assert.equal(await page.locator(".server .error").count(), 0);
  await openBackups();
  await rows.filter({ hasText: "되돌리기 직전" }).waitFor();
  await until("다시 켠 뒤의 자동 백업", async () => (await rows.filter({ hasText: "자동" }).count()) === 2);
  await closePanel();
  log("켜진 채로 백업, 되돌리고 다시 켜기, 친구 초대 다시 열기");

  // 우클릭 메뉴
  await item("내 서버").click({ button: "right" });
  assert.ok(await page.getByRole("menuitem", { name: "삭제" }).isDisabled());
  await shot("menu");
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "종료" }).click();
  await state("꺼짐", 90);
  await until("공유기 포트 닫기", () => ports.size === 0, 15);
  log("서버를 끄면 공유기 포트 닫기");
  await menu("내 서버", "이름 변경");
  await page.locator("dialog input").fill("촬영 서버");
  await page.keyboard.press("Enter");
  await item("촬영 서버").waitFor();
  await menu("촬영 서버", "설정");
  await page.getByLabel("최대 인원").fill("33");
  await page.getByRole("button", { name: "저장" }).click();
  await page.locator("dialog").waitFor({ state: "detached" });
  assert.match(readFileSync(join(data, "servers", "server", "server.properties"), "utf8"), /^max-players=33\r?$/m);
  await menu("촬영 서버", "복제");
  await item("촬영 서버 (복사본)").waitFor();
  await until("복제 끝", async () => !(await page.textContent(".servers")).includes("복제하는 중"));
  // 복제본은 백업 없이 시작하고, 삭제할 때 고르면 백업도 휴지통으로 간다
  await item("촬영 서버 (복사본)").click();
  await openBackups();
  await page.getByText("아직 백업이 없습니다").waitFor();
  await page.getByRole("button", { name: "지금 백업" }).click();
  await rows.filter({ hasText: "직접" }).waitFor({ timeout: 60_000 });
  await closePanel();
  assert.equal(readdirSync(join(data, "backups")).length, 2);
  await item("촬영 서버").first().click();
  await openBackups();
  const manual = rows.filter({ hasText: "보스전 직전" });
  await manual.getByRole("button", { name: "삭제" }).click();
  await page.getByText("백업을 삭제할까요?").waitFor();
  await shot("delete-backup");
  await page.getByRole("button", { name: "휴지통으로 보내기" }).click();
  await manual.waitFor({ state: "detached" });
  assert.ok((await rows.count()) >= 2, "다른 백업까지 지움");
  const binned = powershell("(New-Object -ComObject Shell.Application).Namespace(10).Items() | % { $_.Name }");
  assert.match(binned, /-manual/);
  await closePanel();
  log("백업 하나를 휴지통으로 삭제");
  await menu("촬영 서버 (복사본)", "삭제");
  await page.getByLabel("백업 1개").check();
  await shot("delete");
  await page.getByRole("button", { name: "휴지통으로 보내기" }).click();
  await item("촬영 서버 (복사본)").waitFor({ state: "detached" });
  assert.deepEqual(readdirSync(join(data, "servers")), ["server"]);
  assert.equal(readdirSync(join(data, "backups")).length, 1);
  log("이름 변경, 설정, 복제, 백업과 함께 휴지통 삭제");

  // 켜진 채로 창을 닫으면 저장하고 끈다
  await page.getByRole("button", { name: "시작" }).click();
  await state("실행 중", 240);
  assert.ok(processes("java") > 0);
  const closed = new Promise((resolve) => app.once("exit", resolve));
  powershell(`(Get-Process ServerNook).CloseMainWindow()`);
  assert.equal(await Promise.race([closed, sleep(90_000, "닫히지 않음")]), 0);
  assert.equal(processes("java"), 0);
  assert.match(readFileSync(join(data, "servers", "server", "logs", "latest.log"), "utf8"), /Saving worlds[^]*All RegionFile I\/O tasks to complete/);
  log("창을 닫으면 월드를 저장하고 종료");

  // 업데이트: 새 버전을 스스로 찾아 알리고, 누르면 받아 설치한다
  ({ app, browser, page } = await open(9223));
  await page.getByText(`새 버전 ${newVersion}`).waitFor();
  await shot("update");
  const exited = new Promise((resolve) => app.once("exit", resolve));
  await page.getByRole("button", { name: "업데이트", exact: true }).click();
  assert.equal(await Promise.race([exited, sleep(60_000, "닫히지 않음")]), 0);
  const installed = () => powershell(`(Get-Item '${exe}' -ErrorAction SilentlyContinue).VersionInfo.ProductVersion`);
  await until("새 버전 설치", () => installed() === newVersion, 120);
  await until("새 버전이 스스로 켜짐", () => processes("ServerNook") === 1, 60);
  log("업데이트 설치와 자동 재실행");

  // 업데이트한 앱에서도 서버가 그대로 있다
  powershell("Stop-Process -Name ServerNook -Force");
  await sleep(2000);
  ({ app, browser, page } = await open(9224));
  await item("촬영 서버").waitFor();
  await page.getByText(`버전 ${newVersion}`).waitFor();
  await page.getByRole("button", { name: "업데이트 확인" }).click();
  await page.getByText("최신 버전입니다").waitFor();
  await shot("updated");
  await page.getByRole("button", { name: "비공식 앱 · 정보" }).click();
  await page.getByText("NOT AN OFFICIAL MINECRAFT PRODUCT").waitFor();
  await page.getByRole("button", { name: "오픈소스 라이선스 보기" }).click();
  await page.locator(".licenses", { hasText: "Microsoft WebView2 SDK" }).waitFor();
  await shot("about");
  await page.keyboard.press("Escape");
  log("업데이트 뒤에도 서버 유지, 비공식 고지와 라이선스");

  // 켜진 채로 제거하면 앱을 강제로 끄지 않고 닫기를 기다리며, 서버와 월드는 남긴다
  const world = () => readdirSync(join(data, "servers", "server"), { recursive: true }).some((f) => f.endsWith("level.dat"));
  assert.ok(world());
  uninstall();
  await sleep(5000);
  assert.equal(app.exitCode, null, "제거 프로그램이 앱을 끔");
  assert.ok(existsSync(exe));
  powershell(`(Get-Process ServerNook).CloseMainWindow()`);
  await until("앱을 닫은 뒤 제거", () => !existsSync(exe), 40);
  assert.equal(app.exitCode, 0);
  assert.ok(world(), "월드가 지워짐");
  log("앱을 닫으면 제거되고 서버와 월드는 남음");
} catch (error) {
  await shot("failure").catch(() => {});
  writeFileSync(join(shots, "failure.txt"), `${error.stack}\n\n${await page.textContent("body").catch(() => "")}`);
  throw error;
} finally {
  await browser.close().catch(() => {});
  app.kill();
  fake.close();
  router.close();
  search.close();
}
