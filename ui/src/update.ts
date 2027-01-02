import { api, asFriendly, type Friendly, type Snapshot } from "./api";
import { button, errorBox, fill, h, showDialog } from "./dom";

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
          about(current),
          error,
        ];
      }
      return [
        h("small", { textContent: this.message || `버전 ${current}` }),
        button("업데이트 확인", () => void this.check(), "link"),
        about(current),
        error,
      ];
    });
  }

  private async check() {
    this.error = null;
    this.message = "확인하는 중";
    this.draw();
    try {
      this.message = (await api.checkUpdate()) ? "" : "최신 버전입니다";
    } catch (e) {
      this.message = "";
      this.error = asFriendly(e);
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

const about = (version: string) => button("비공식 앱 · 정보", () => showAbout(version), "link");

function showAbout(version: string) {
  const licenses = h("pre", { className: "licenses", tabIndex: 0, hidden: true });
  const show = button("오픈소스 라이선스 보기", async () => {
    // 길어서 볼 때만 읽는다.
    licenses.textContent = (await import("../licenses.txt?raw")).default;
    licenses.hidden = false;
    show.remove();
  });
  const text = [
    `EasyMCServer ${version}`,
    "Mojang과 Microsoft가 만들거나 승인한 프로그램이 아니며, 두 회사와 관련이 없습니다.\nNOT AN OFFICIAL MINECRAFT PRODUCT. NOT APPROVED BY OR ASSOCIATED WITH MOJANG OR MICROSOFT.",
    "만든 사람: Reridy (MIT 라이선스, 보증 없음)\n문의: https://github.com/Reridy/EasyMinecraftServer/issues",
  ];
  const body = [...text.map((textContent) => h("p", { className: "notes", textContent })), show, licenses];
  showDialog({ title: "정보", accept: "확인", body, onAccept: async () => {} });
}

function showNotes(version: string, notes: string) {
  const body = [h("p", { className: "notes", textContent: notes })];
  showDialog({ title: `${version}에서 바뀐 점`, accept: "확인", body, onAccept: async () => {} });
}
