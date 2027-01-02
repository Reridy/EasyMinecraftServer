import { api, asFriendly, type Backup, type ServerView } from "./api";
import { button, errorBox, fill, h, showDialog, showPanel } from "./dom";

const reasons = { manual: "직접", auto: "자동", beforeRestore: "되돌리기 직전" };

export const gigabytes = (bytes: number) =>
  bytes < 1e8 ? `${Math.max(0.1, bytes / 1024 ** 2).toFixed(1)}MB` : `${(bytes / 1024 ** 3).toFixed(1)}GB`;

const when = (time: number) => new Date(time).toLocaleString("ko-KR", { dateStyle: "medium", timeStyle: "short" });

/** 서버 한 대의 백업 목록. `run`은 되돌리기의 실패를 서버 화면에 보여 준다. */
export class BackupPanel {
  private readonly name = h("input", { maxLength: 50, placeholder: "이름 (예: 보스전 직전)", ariaLabel: "백업 이름" });
  private readonly make = button("지금 백업", () => void this.backUp(), "accent");
  private readonly status = h("small", { role: "status" });
  private readonly error = h("div");
  private readonly total = h("small");
  private readonly list = h("ul", { className: "backups" });
  private readonly dialog: HTMLDialogElement;
  private shown = -1;
  private asked = 0;

  constructor(
    private view: ServerView,
    private readonly run: (action: () => Promise<unknown>) => void,
    onclose: () => void,
  ) {
    this.name.onkeydown = (e) => {
      if (e.key === "Enter" && !e.isComposing && !this.make.disabled) void this.backUp();
    };
    const openFolder = button("백업 폴더 열기", () => void this.attempt(() => api.openBackups(view.id)));
    const note =
      "서버를 켤 때마다 자동으로 백업하고 최근 10개를 남깁니다. 백업은 이 PC의 같은 드라이브에 있으니, 중요한 것은 다른 곳에 복사해 두세요.";
    this.dialog = showPanel(
      `${view.name} 백업`,
      [
        h("div", { className: "row" }, this.name, this.make),
        this.status,
        this.error,
        this.list,
        h("div", { className: "row between" }, this.total, openFolder),
        h("small", { textContent: note }),
      ],
      onclose,
    );
    this.update(view);
  }

  update(view: ServerView) {
    this.view = view;
    const ready = (view.state === "stopped" || view.state === "running") && !view.busy && !view.backupStep;
    this.make.disabled = !ready;
    this.status.textContent = view.backupStep ?? (ready ? "" : view.stateText);
    for (const b of this.list.querySelectorAll("button")) b.disabled = !ready;
    if (view.backups !== this.shown) {
      this.shown = view.backups;
      void this.attempt(() => this.load());
    }
  }

  private async load() {
    const asked = ++this.asked;
    const { items, total } = await api.backups(this.view.id);
    if (asked !== this.asked) return;
    this.total.textContent = items.length ? `모두 ${items.length}개, ${gigabytes(total)}` : "";
    fill(this.list, items, () =>
      items.length ? items.map((b) => this.row(b)) : [h("li", { textContent: "아직 백업이 없습니다." })],
    );
    this.update(this.view);
  }

  private row(backup: Backup) {
    const details = [reasons[backup.reason], gigabytes(backup.size)];
    if (backup.skipped.length) details.push(`서버가 잠가 담지 못한 플러그인 파일 ${backup.skipped.length}개`);
    return h(
      "li",
      { title: backup.skipped.join("\n") },
      h(
        "div",
        {},
        h("span", { textContent: [when(backup.time), backup.name].filter(Boolean).join(" · ") }),
        h("small", { textContent: details.join(" · ") }),
      ),
      h(
        "div",
        { className: "row" },
        button("되돌리기", () => void this.attempt(() => this.confirm(backup))),
        button("삭제", () => this.remove(backup)),
      ),
    );
  }

  private async backUp() {
    await this.attempt(async () => {
      await api.backUp(this.view.id, this.name.value);
      this.name.value = "";
    });
  }

  private remove(backup: Backup) {
    showDialog({
      title: "백업을 삭제할까요?",
      accept: "휴지통으로 보내기",
      dangerous: true,
      body: [
        h("p", {
          textContent: `${when(backup.time)}${backup.name ? ` '${backup.name}'` : ""} 백업(${gigabytes(backup.size)})을 삭제합니다.\n지금 월드는 그대로입니다. 디스크 공간은 휴지통을 비워야 늘어납니다.`,
        }),
      ],
      onAccept: () => api.deleteBackup(this.view.id, backup.file),
    });
  }

  private async confirm(backup: Backup) {
    const { id } = this.view;
    const restart = this.view.state === "running";
    const online = restart ? await api.online(id) : null;
    const everything = h("input", { type: "checkbox" });
    const lines = [
      `${when(backup.time)}${backup.name ? ` '${backup.name}'` : ""} 백업으로 월드를 되돌립니다.`,
      "이 시각 뒤에 지은 것과 얻은 아이템이 사라집니다.",
      "지금 상태는 먼저 백업하므로 다시 돌아올 수 있습니다.",
    ];
    if (online) lines.push(`접속한 ${online}명은 끊기며, 서버가 다시 켜진 뒤 들어와야 합니다.`);
    else if (restart && online === null) lines.push("접속한 사람이 있으면 끊기며, 서버가 다시 켜진 뒤 들어와야 합니다.");
    showDialog({
      title: "월드를 되돌릴까요?",
      accept: restart ? "되돌리고 다시 켜기" : "되돌리기",
      dangerous: true,
      body: [
        h("p", { textContent: lines.join("\n") }),
        h("label", { className: "check" }, everything, "설정과 플러그인도 되돌리기"),
        h("small", { textContent: "선택하면 화이트리스트, 관리자 목록, 메모리도 그때로 돌아갑니다. 내보낸 친구가 다시 들어올 수 있습니다." }),
      ],
      onAccept: async () => {
        this.dialog.close();
        // 오래 걸리므로 기다리지 않는다. 진행과 실패는 서버 화면에 나온다.
        this.run(() => api.restore(id, backup.file, everything.checked, restart));
      },
    });
  }

  private async attempt(action: () => Promise<unknown>) {
    this.error.replaceChildren();
    try {
      await action();
    } catch (e) {
      this.error.replaceChildren(errorBox(asFriendly(e)));
    }
  }
}
