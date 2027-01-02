import { listen } from "@tauri-apps/api/event";

import { api, type ServerView, type Snapshot } from "./api";
import { CreatePage } from "./create";
import { button, fill, h, showMenu } from "./dom";
import { deleteServer, renameServer, ServerPage, serverMenu } from "./server";
import "./style.css";
import { UpdatePanel } from "./update";

let snapshot: Snapshot;
/** 보고 있는 서버. 없으면 만들기 화면. */
let selected: string | null = null;
let create: CreatePage | null = null;
/** 서버마다 화면을 남겨 두어 적던 명령과 콘솔 위치를 잃지 않는다. */
const pages = new Map<string, ServerPage>();

const list = h("ul", { className: "servers", role: "listbox", tabIndex: 0, ariaLabel: "서버 목록" });
const page = h("main");
const updates = new UpdatePanel();

function select(id: string | null) {
  selected = id;
  draw();
}

function pageOf(server: ServerView) {
  let found = pages.get(server.id);
  if (!found) pages.set(server.id, (found = new ServerPage(server)));
  return found;
}

/** 다른 서버를 보고 있어도 우클릭한 서버에서 실행하고, 결과를 볼 수 있게 그 서버로 옮긴다. */
const runOn = (server: ServerView) => (action: () => Promise<unknown>) => {
  select(server.id);
  void pageOf(server).run(action);
};

function draw() {
  const { servers } = snapshot;
  fill(list, [selected, servers.map((s) => [s.id, s.name, s.stateText, s.state])], () =>
    servers.map((s) => {
      const item = h(
        "li",
        { role: "option", ariaSelected: String(s.id === selected), onclick: () => select(s.id) },
        h("span", { textContent: s.name }),
        h("small", { textContent: s.stateText }),
      );
      item.dataset.id = s.id;
      item.dataset.state = s.state;
      return item;
    }),
  );
  const current = servers.find((s) => s.id === selected);
  let element: HTMLElement;
  if (current) {
    const view = pageOf(current);
    view.update(current);
    element = view.element;
  } else {
    create ??= new CreatePage((id) => {
      create = null;
      void refresh().then(() => select(id));
    });
    create.update(snapshot);
    element = create.element;
  }
  if (page.firstChild !== element) page.replaceChildren(element);
  updates.update(snapshot);
}

async function refresh() {
  const before = snapshot?.servers ?? [];
  snapshot = await api.snapshot();
  const ids = new Set(snapshot.servers.map((s) => s.id));
  for (const id of pages.keys()) if (!ids.has(id)) pages.delete(id);
  if (selected && !ids.has(selected)) {
    // 보고 있던 서버가 삭제되면 그 자리의 서버를 보여 준다.
    const index = before.findIndex((s) => s.id === selected);
    selected = (snapshot.servers[index] ?? snapshot.servers.at(-1))?.id ?? null;
  }
  draw();
}

list.oncontextmenu = (e) => {
  const id = (e.target as Element).closest<HTMLElement>("li")?.dataset.id;
  const server = snapshot.servers.find((s) => s.id === id);
  if (server) showMenu(e.clientX, e.clientY, serverMenu(server, runOn(server), () => {
    select(server.id);
    pageOf(server).openBackups();
  }));
};
list.onkeydown = (e) => {
  const { servers } = snapshot;
  const index = servers.findIndex((s) => s.id === selected);
  const step = { ArrowDown: 1, ArrowUp: -1 }[e.key];
  if (step && servers[index + step]) {
    e.preventDefault();
    select(servers[index + step].id);
  }
  const current = servers[index];
  if (!current) return;
  if (e.key === "F2") renameServer(current);
  if (e.key === "Delete") runOn(current)(() => deleteServer(current, runOn(current)));
};
// 웹 페이지용 기본 메뉴(새로 고침 등)는 글을 고치는 칸에서만 쓴다.
addEventListener("contextmenu", (e) => {
  if (!(e.target as Element).closest("input, .console")) e.preventDefault();
});

document.body.append(
  h("aside", {}, list, button("+ 새 서버", () => select(null)), updates.element),
  page,
);
// 먼저 듣기 시작하고 읽어야 그 사이의 변화를 놓치지 않는다.
await listen("changed", () => void refresh());
snapshot = await api.snapshot();
select(snapshot.servers[0]?.id ?? null);
