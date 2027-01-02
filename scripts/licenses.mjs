// 설치 파일에 들어가는 다른 사람의 코드와 그 라이선스를 모아 앱의 정보 창에 보일 글을 만든다.
// 라이선스 글을 찾지 못한 것이 있으면 고지 없이 배포하지 않도록 빌드를 멈춘다.
import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

const root = join(import.meta.dirname, "..");
const own = (name) => readFileSync(join(root, "app/licenses", name), "utf8");

/** 배포본에 라이선스 파일이 빠진 것. 같은 저자의 파일이나 같은 라이선스의 글로 대신한다. */
const missing = {
  "alloc-stdlib": (texts) => texts("alloc-no-stdlib"),
  selectors: (texts) => texts("cssparser"),
  "webview2-com": () => [own("webview2-rs.txt")],
  "webview2-com-macros": () => [own("webview2-rs.txt")],
  "webview2-com-sys": () => [own("webview2-rs.txt")],
};

const args = ["metadata", "--locked", "--format-version", "1", "--filter-platform", "x86_64-pc-windows-msvc"];
const metadata = JSON.parse(execFileSync("cargo", args, { cwd: root, encoding: "utf8", maxBuffer: 1 << 28 }));
const packages = new Map(metadata.packages.map((p) => [p.id, p]));
const nodes = new Map(metadata.resolve.nodes.map((n) => [n.id, n]));

// 빌드나 시험에만 쓰는 것은 설치 파일에 들어가지 않는다.
const used = new Set();
const waiting = [metadata.packages.find((p) => p.name === "easyserver-app").id];
while (waiting.length) {
  const id = waiting.pop();
  if (used.has(id)) continue;
  used.add(id);
  for (const d of nodes.get(id).deps) if (d.dep_kinds.some((k) => k.kind === null)) waiting.push(d.pkg);
}
const crates = [...used].map((id) => packages.get(id)).filter((p) => p.source);

function files(folder, license) {
  const names = readdirSync(folder, { withFileTypes: true })
    .filter((f) => f.isFile() && /^(licen[sc]e|copying|notice|copyright|unlicense)/i.test(f.name))
    .map((f) => f.name);
  // 고를 수 있으면 MIT를 따른다. 저작권과 고지 파일은 함께 남긴다.
  const choice = /MIT/.test(license) && !/ AND /.test(license) && names.some((n) => /mit/i.test(n));
  const kept = choice ? names.filter((n) => /mit|notice|copyright/i.test(n)) : names;
  return kept.map((n) => readFileSync(join(folder, n), "utf8"));
}

function texts(name) {
  const found = crates.filter((p) => p.name === name).flatMap((p) => files(dirname(p.manifest_path), p.license ?? ""));
  return found.length || !missing[name] ? found : missing[name](texts);
}

const npm = JSON.parse(readFileSync(join(root, "node_modules/@tauri-apps/api/package.json"), "utf8"));
const parts = [
  ...crates.map((p) => ({
    title: `${p.name} ${p.version} (${p.license}) https://crates.io/crates/${p.name}/${p.version}`,
    found: files(dirname(p.manifest_path), p.license ?? ""),
    name: p.name,
  })),
  { title: `${npm.name} ${npm.version} (${npm.license})`, found: files(join(root, "node_modules/@tauri-apps/api"), npm.license) },
  { title: "Rust standard library (MIT OR Apache-2.0) https://github.com/rust-lang/rust", found: [own("rust-standard-library.txt")] },
  { title: "Microsoft WebView2 SDK (BSD-3-Clause)", found: [own("microsoft-webview2-sdk.txt")] },
];

/** 같은 글은 한 번만 싣는다. */
const groups = new Map();
for (const { title, found, name } of parts) {
  const all = found.length ? found : name ? texts(name) : [];
  if (!all.length) throw new Error(`${title}: 라이선스 글이 없습니다. scripts/licenses.mjs의 missing에 추가하세요.`);
  for (const text of all) {
    const clean = text.replace(/\r\n?/g, "\n").replace(/^\n+|\s+$/g, "");
    groups.set(clean, (groups.get(clean) ?? new Set()).add(title));
  }
}
const line = "=".repeat(72);
const sections = [...groups].map(([text, titles]) => `${line}\n${[...titles].sort().join("\n")}\n${line}\n\n${text}\n`);
const intro = "이 앱은 아래 오픈소스 소프트웨어를 포함합니다. 각 항목의 소스 코드는 적힌 주소에서 받을 수 있습니다.\n";
writeFileSync(join(root, "ui/licenses.txt"), [intro, ...sections.sort()].join("\n"));
console.log(`라이선스 고지: ${parts.length}개, 글 ${groups.size}개`);
