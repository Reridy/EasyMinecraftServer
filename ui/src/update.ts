import { api, asFriendly, type Friendly, type Snapshot } from "./api";
import { button, errorBox, field, fill, h, showDialog } from "./dom";

/** 왼쪽 아래의 앱 버전과 업데이트. */
export class UpdatePanel {
  readonly element = h("div", { className: "update" });
  private message = "";
  private error: Friendly | null = null;
  private last: Snapshot | null = null;

  update(snapshot: Snapshot) {
    this.last = snapshot;
    this.draw();
  }

  private draw() {
    if (!this.last) return;
    const { current, found, progress } = this.last.update;
    const idle = !this.last.creating && this.last.servers.every((s) => s.state === "stopped" && !s.busy);
    fill(this.element, [this.last.update, idle, this.message, this.error], () => {
      const error = this.error && errorBox(this.error);
      if (progress !== null) {
        return [h("span", { textContent: `새 버전 받는 중 ${Math.floor(progress * 100)}%` }), h("progress", { max: 1, value: progress })];
      }
      if (found) {
        const install = button("업데이트", () => void this.install(), "accent");
        install.disabled = !idle;
        const hint = idle ? "앱이 닫혔다가 새 버전으로 다시 켜집니다." : "켜진 서버를 모두 끄면 업데이트할 수 있습니다.";
        return [
          h("strong", { textContent: `새 버전 ${found.version}` }),
          install,
          found.notes && button("바뀐 점", () => showNotes(found.version, found.notes), "link"),
          h("small", { textContent: hint }),
          error,
        ];
      }
      return [
        h("small", { textContent: this.message || `버전 ${current}` }),
        button("업데이트 확인", () => void this.check(), "link"),
        error,
      ];
    });
  }

  private async check() {
    this.error = null;
    this.message = "확인하는 중";
    this.draw();
    try {
      if (!(await api.hasUpdateKey())) {
        this.message = "";
        enterKey();
      } else {
        this.message = (await api.checkUpdate()) ? "" : "최신 버전입니다";
      }
    } catch (e) {
      this.message = "";
      this.error = asFriendly(e);
      if (this.error.cause.includes("키")) enterKey();
    }
    this.draw();
  }

  private async install() {
    this.error = null;
    try {
      await api.installUpdate();
    } catch (e) {
      this.error = asFriendly(e);
    }
    this.draw();
  }
}

function showNotes(version: string, notes: string) {
  const body = [h("p", { className: "notes", textContent: notes })];
  showDialog({ title: `${version}에서 바뀐 점`, accept: "확인", body, onAccept: async () => {} });
}

function enterKey() {
  const key = h("input", { type: "password", autocomplete: "off", placeholder: "github_pat_…" });
  const step = (text: string) => h("li", { textContent: text });
  showDialog({
    title: "업데이트 키 넣기",
    accept: "저장",
    body: [
      h("p", { textContent: "앱 저장소가 비공개라 읽기 전용 키가 한 번 필요합니다. 키는 이 PC의 Windows 자격 증명 관리자에만 저장합니다." }),
      h(
        "ol",
        {},
        step("아래 버튼으로 GitHub의 키 만들기 화면을 엽니다."),
        step("Repository access에서 Only select repositories를 누르고 EasyMinecraftServer만 고릅니다."),
        step("Permissions에 Contents가 Read-only로 있는지 확인하고 Generate token을 누릅니다."),
        step("나온 키를 복사해 아래에 붙여 넣습니다."),
      ),
      h("div", {}, button("키 만들기 화면 열기", () => void api.openNewKey())),
      field("GitHub 키", key),
    ],
    onAccept: () => api.saveUpdateKey(key.value),
  });
}
