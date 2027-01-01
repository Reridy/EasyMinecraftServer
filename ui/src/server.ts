import { api, asFriendly, type Friendly, type ServerView } from "./api";
import { ConsoleView } from "./console";
import { whole } from "./create";
import { button, errorBox, field, fill, h, showDialog, type MenuItem } from "./dom";

const isStopped = (s: ServerView) => s.state === "stopped";
const isIdle = (s: ServerView) => isStopped(s) && !s.busy;
const canStop = (s: ServerView) => s.state === "starting" || s.state === "running";

/** 서버 한 대의 화면. */
export class ServerPage {
  readonly element = h("section", { className: "server" });
  private readonly title = h("h1");
  private readonly state = h("strong", { className: "state" });
  private readonly summary = h("small");
  private readonly actions = h("div", { className: "row" });
  private readonly error = h("div");
  private readonly address = h("div", { className: "stack" });
  private readonly players = h("ul", { className: "players" });
  private readonly command = h("input", { placeholder: "서버 명령 (예: op 닉네임)", spellcheck: false, ariaLabel: "서버 명령" });
  private readonly send = button("보내기", () => this.sendCommand());
  private readonly console: ConsoleView;
  /** 서버 상태와 무관한, 방금 누른 동작의 실패. */
  private failure: Friendly | null = null;

  constructor(private view: ServerView) {
    const { id } = view;
    this.console = new ConsoleView(id);
    const player = h("input", { maxLength: 16, placeholder: "친구의 닉네임", spellcheck: false, ariaLabel: "친구의 닉네임" });
    const add = () =>
      this.run(async () => {
        await api.addPlayer(id, player.value);
        player.value = "";
      });
    onEnter(player, add);
    onEnter(this.command, () => this.sendCommand());
    this.element.append(
      h("header", {}, h("div", {}, h("div", { className: "row" }, this.title, this.state), this.summary), this.actions),
      this.error,
      h(
        "div",
        { className: "cards" },
        h("div", { className: "card" }, h("h2", { textContent: "접속 주소" }), this.address),
        h(
          "div",
          { className: "card" },
          h("h2", { textContent: "들어올 수 있는 사람" }),
          h("div", { className: "row" }, player, button("추가", add)),
          this.players,
        ),
      ),
      this.console.element,
      h("div", { className: "row" }, this.command, this.send),
    );
    this.update(view);
  }

  get id() {
    return this.view.id;
  }

  update(view: ServerView) {
    this.view = view;
    const { id } = view;
    this.title.textContent = view.name;
    this.state.textContent = view.stateText;
    this.state.dataset.state = view.state;
    this.summary.textContent = view.summary;
    this.command.disabled = this.send.disabled = view.state !== "running";

    fill(this.actions, [view.state, view.busy, view.canForceStop], () => {
      const start = button("시작", () => this.run(() => api.start(id)), "accent");
      const stop = button("종료", () => this.run(() => api.stop(id)));
      start.disabled = !isIdle(view);
      stop.disabled = !canStop(view);
      return [
        button("서버 폴더 열기", () => this.run(() => api.openFolder(id))),
        view.canForceStop && button("강제 종료", () => this.run(() => api.forceStop(id)), "danger"),
        isStopped(view) ? start : stop,
      ];
    });

    this.drawError();

    fill(this.address, [view.state, view.localAddress, view.publicAddress, view.inviteStep], () => {
      if (view.state !== "running") return [h("small", { textContent: "서버를 켜면 주소가 나옵니다." })];
      return [
        h("small", { textContent: "내 PC에서" }),
        this.copyRow(view.localAddress, "내 PC 주소"),
        h("small", { textContent: "친구에게 보낼 주소" }),
        ...this.invite(view),
      ];
    });

    fill(this.players, view.players, () =>
      view.players.map(({ name, pending }) =>
        h(
          "li",
          {},
          h("span", { textContent: pending ? `${name} (서버가 켜지면 추가)` : name }),
          button("빼기", () => this.run(() => api.removePlayer(id, name))),
        ),
      ),
    );
    void this.console.refresh();
  }

  async run(action: () => Promise<unknown>) {
    this.failure = null;
    try {
      await action();
    } catch (e) {
      this.failure = asFriendly(e);
    }
    this.drawError();
  }

  private drawError() {
    const error = this.failure ?? this.view.error;
    fill(this.error, error, () => [error && errorBox(error)]);
  }

  private invite(view: ServerView): Node[] {
    if (view.publicAddress) return [this.copyRow(view.publicAddress, "친구용 주소")];
    if (view.inviteStep) {
      return [h("span", { textContent: view.inviteStep }), h("progress"), button("취소", () => this.run(() => api.cancelInvite(view.id)))];
    }
    const hint = "외부 서비스 playit.gg로 연결합니다. 처음 한 번 브라우저에서 승인해야 하며, 내 IP는 친구에게 보이지 않습니다.";
    return [button("친구 초대", () => this.run(() => api.invite(view.id)), "accent"), h("small", { textContent: hint })];
  }

  private copyRow(address: string, label: string) {
    const input = h("input", { value: address, readOnly: true, ariaLabel: label });
    return h("div", { className: "row" }, input, button("복사", () => this.run(() => navigator.clipboard.writeText(address))));
  }

  private sendCommand() {
    const command = this.command.value;
    this.command.value = "";
    void this.run(() => api.sendCommand(this.id, command));
  }
}

function onEnter(input: HTMLInputElement, action: () => unknown) {
  input.onkeydown = (e) => {
    if (e.key === "Enter" && !e.isComposing) void action();
  };
}

// ── 서버 목록의 우클릭 메뉴 ──

/** `run`은 실패를 그 서버의 화면에 보여 준다. */
export function serverMenu(s: ServerView, run: (action: () => Promise<unknown>) => void): MenuItem[] {
  const copy = (text: string) => () => run(() => navigator.clipboard.writeText(text));
  return [
    isStopped(s)
      ? { text: "시작", run: () => run(() => api.start(s.id)), disabled: s.busy }
      : { text: "종료", run: () => run(() => api.stop(s.id)), disabled: !canStop(s) },
    "line",
    { text: "내 PC 주소 복사", run: copy(s.localAddress), disabled: s.state !== "running" },
    { text: "친구용 주소 복사", run: copy(s.publicAddress ?? ""), disabled: !s.publicAddress },
    { text: "서버 폴더 열기", run: () => run(() => api.openFolder(s.id)) },
    "line",
    { text: "이름 변경", key: "F2", run: () => renameServer(s), disabled: s.busy },
    { text: "설정", run: () => run(() => editSettings(s)), disabled: !isIdle(s) },
    { text: "복제", run: () => run(() => api.duplicate(s.id)), disabled: !isIdle(s) },
    "line",
    { text: "삭제", key: "Delete", run: () => deleteServer(s, run), disabled: !isIdle(s) },
  ];
}

export function renameServer(s: ServerView) {
  if (s.busy) return;
  const name = h("input", { value: s.name, maxLength: 50 });
  showDialog({ title: "이름 변경", accept: "바꾸기", body: [field("서버 이름", name)], onAccept: () => api.rename(s.id, name.value) });
}

export function deleteServer(s: ServerView, run: (action: () => Promise<unknown>) => void) {
  if (!isIdle(s)) return;
  const text = `'${s.name}' 서버를 삭제할까요?\n월드도 함께 삭제됩니다. 휴지통을 비우기 전까지는 복원할 수 있습니다.`;
  showDialog({
    title: "서버 삭제",
    accept: "휴지통으로 보내기",
    dangerous: true,
    body: [h("p", { textContent: text })],
    onAccept: async () => run(() => api.delete(s.id)),
  });
}

async function editSettings(s: ServerView) {
  const now = await api.settings(s.id);
  const gb = now.memoryMb / 1024;
  const number = (value: number, max: number) => h("input", { type: "number", min: "1", max: String(max), value: String(value) });
  const memory = number(+gb.toFixed(2), Math.max(64, gb));
  memory.step = "any";
  const players = number(now.maxPlayers, Math.max(200, now.maxPlayers));
  const port = number(now.port, 65535);
  const portHint = "서버 여러 개를 동시에 켤 때만 서로 다르게 바꾸세요. 바꾸면 친구 초대를 다시 해야 하고 주소가 달라질 수 있습니다.";
  showDialog({
    title: `${s.name} 설정`,
    accept: "저장",
    body: [
      field("서버 메모리 (GB)", memory, "게임을 같은 PC에서 켠다면 PC 메모리의 절반 이하를 권장합니다."),
      field("최대 인원", players),
      field("포트", port, portHint),
    ],
    onAccept: () => {
      const memoryMb = memory.valueAsNumber === +gb.toFixed(2) ? now.memoryMb : Math.round(memory.valueAsNumber * 1024);
      const ok = whole(port) <= 65535;
      return api.applySettings(s.id, {
        memoryMb: memoryMb > 0 && memoryMb < 1e9 ? memoryMb : 0,
        maxPlayers: whole(players),
        port: ok ? whole(port) : 0,
      });
    },
  });
}
