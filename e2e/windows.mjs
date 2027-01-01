// 설치한 진짜 앱을 Windows에서 켜고, 사람이 누르는 것처럼 WebView2 화면을 조작한다.
// 앱 데이터와 설치 위치를 실제로 쓰므로 CI의 일회용 PC에서만 돌린다.
// 사용: node e2e/windows.mjs <설치 파일> <더 높은 버전의 설치 파일> <그 버전> <스크린샷 폴더>
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

import { chromium } from "playwright-core";

assert.equal(process.env.GITHUB_ACTIONS, "true", "CI에서만 돌립니다.");
const [installer, newer, newVersion, shots] = process.argv.slice(2);
const data = join(process.env.LOCALAPPDATA, "EasyMinecraftServer");
const exe = join(process.env.LOCALAPPDATA, "Easy Minecraft Server", "EasyMinecraftServer.exe");
mkdirSync(shots, { recursive: true });

const powershell = (script) => execFileSync("powershell", ["-NoProfile", "-Command", script], { encoding: "utf8" }).trim();
const processes = (name) => Number(powershell(`@(Get-Process ${name} -ErrorAction SilentlyContinue).Count`));
const log = (text) => console.log(`✓ ${text}`);

async function until(what, check, seconds = 60) {
  for (const end = Date.now() + seconds * 1000; Date.now() < end; await sleep(500)) if (await check()) return;
  throw new Error(`시간 초과: ${what}`);
}

// 비공개 GitHub 저장소를 흉내 낸다. 키가 맞아야만 릴리스와 파일을 준다.
const key = "github_pat_test";
const file = readFileSync(newer);
const fake = createServer((request, response) => {
  if (request.headers.authorization !== `Bearer ${key}`) return response.writeHead(401).end();
  if (request.url === "/repo/asset") return response.end(file);
  const digest = `sha256:${createHash("sha256").update(file).digest("hex")}`;
  const assets = [{ name: "EasyMinecraftServer-setup.exe", url: `${repo}/asset`, digest }];
  response.end(JSON.stringify({ tag_name: `v${newVersion}`, body: "- 시험용 새 버전", assets }));
});
await new Promise((ready) => fake.listen(0, "127.0.0.1", ready));
const repo = `http://127.0.0.1:${fake.address().port}/repo`;

/** 화면에 연결하지 못하면 바탕 화면과 프로세스 목록을 남긴다. */
function explainNoScreen(app, problem) {
  console.log("연결 오류:", problem?.message, "\n앱 종료 코드:", app.exitCode);
  const names = "msedgewebview2.exe|EasyMinecraftServer.exe";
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
  execFileSync("reg", ["add", policy, "/v", "EasyMinecraftServer.exe", "/d", `--remote-debugging-port=${port}`, "/f"]);
  const env = { ...process.env, EASYSERVER_UPDATE_REPO: repo };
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

execFileSync(installer, ["/S"]);
assert.ok(existsSync(exe), "설치된 exe 없음");
log("설치");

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

  // 우클릭 메뉴
  await item("내 서버").click({ button: "right" });
  assert.ok(await page.getByRole("menuitem", { name: "삭제" }).isDisabled());
  await shot("menu");
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "종료" }).click();
  await state("꺼짐", 90);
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
  await menu("촬영 서버 (복사본)", "삭제");
  await page.getByRole("button", { name: "휴지통으로 보내기" }).click();
  await item("촬영 서버 (복사본)").waitFor({ state: "detached" });
  assert.deepEqual(readdirSync(join(data, "servers")), ["server"]);
  log("이름 변경, 설정, 복제, 휴지통 삭제");

  // 켜진 채로 창을 닫으면 저장하고 끈다
  await page.getByRole("button", { name: "시작" }).click();
  await state("실행 중", 240);
  assert.ok(processes("java") > 0);
  const closed = new Promise((resolve) => app.once("exit", resolve));
  powershell(`(Get-Process EasyMinecraftServer).CloseMainWindow()`);
  assert.equal(await Promise.race([closed, sleep(90_000, "닫히지 않음")]), 0);
  assert.equal(processes("java"), 0);
  assert.match(readFileSync(join(data, "servers", "server", "logs", "latest.log"), "utf8"), /Saving worlds[^]*All RegionFile I\/O tasks to complete/);
  log("창을 닫으면 월드를 저장하고 종료");

  // 업데이트: 틀린 키는 거절하고, 맞는 키로 받아 설치한다
  ({ app, browser, page } = await open(9223));
  await page.getByRole("button", { name: "업데이트 확인" }).click();
  await page.getByLabel("GitHub 키").fill("github_pat_wrong");
  await page.getByRole("button", { name: "저장" }).click();
  await page.getByText("GitHub 키가 맞지 않거나").waitFor();
  await page.getByLabel("GitHub 키").fill(key);
  await page.getByRole("button", { name: "저장" }).click();
  await page.getByText(`새 버전 ${newVersion}`).waitFor();
  await page.locator("dialog").waitFor({ state: "detached" });
  await shot("update");
  const exited = new Promise((resolve) => app.once("exit", resolve));
  await page.getByRole("button", { name: "업데이트", exact: true }).click();
  assert.equal(await Promise.race([exited, sleep(60_000, "닫히지 않음")]), 0);
  const installed = () => powershell(`(Get-Item '${exe}' -ErrorAction SilentlyContinue).VersionInfo.ProductVersion`);
  await until("새 버전 설치", () => installed() === newVersion, 120);
  await until("새 버전이 스스로 켜짐", () => processes("EasyMinecraftServer") === 1, 60);
  log("업데이트 설치와 자동 재실행");

  // 업데이트한 앱에서도 서버와 키가 그대로 있다
  powershell("Stop-Process -Name EasyMinecraftServer -Force");
  await sleep(2000);
  ({ app, browser, page } = await open(9224));
  await item("촬영 서버").waitFor();
  await page.getByText(`버전 ${newVersion}`).waitFor();
  await page.getByRole("button", { name: "업데이트 확인" }).click();
  await page.getByText("최신 버전입니다").waitFor();
  await shot("updated");
  log("업데이트 뒤에도 서버와 키 유지");
} catch (error) {
  await shot("failure").catch(() => {});
  writeFileSync(join(shots, "failure.txt"), `${error.stack}\n\n${await page.textContent("body").catch(() => "")}`);
  throw error;
} finally {
  await browser.close().catch(() => {});
  app.kill();
  fake.close();
}
