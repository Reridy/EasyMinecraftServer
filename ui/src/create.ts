import { api, asFriendly, type PaperVersion, type Snapshot } from "./api";
import { button, errorBox, field, fill, h } from "./dom";

/** 새 서버 만들기 화면. 다른 서버를 보고 돌아와도 적던 내용이 남는다. */
export class CreatePage {
  readonly element: HTMLElement;
  private versions: PaperVersion[] = [];
  private readonly version = h("select", { onchange: () => void this.updateNote() });
  private readonly note = h("p", { className: "warning" });
  private readonly memory = h("input", { type: "number", min: "1", max: "64", value: "2" });
  private readonly memoryHint = h("small");
  private readonly form: HTMLFieldSetElement;
  private readonly progress = h("div", { className: "progress" });
  private readonly error = h("div");

  constructor(created: (id: string) => void) {
    const name = h("input", { value: "내 서버", maxLength: 50 });
    const nickname = h("input", { maxLength: 16, placeholder: "예: Steve", spellcheck: false });
    const players = h("input", { type: "number", min: "1", max: "200", value: "10" });
    const eula = h("input", { type: "checkbox" });

    const submit = async () => {
      this.error.replaceChildren();
      const version = this.versions.find((v) => v.id === this.version.value);
      if (!version) {
        const fix = "목록이 비어 있으면 인터넷을 확인하고 '목록 다시 받기'를 누르세요.";
        this.error.replaceChildren(errorBox({ cause: "마인크래프트 버전을 고르지 않았습니다.", fix }));
        return;
      }
      this.form.disabled = true;
      try {
        const id = await api.create({
          name: name.value,
          version,
          memoryMb: whole(this.memory) * 1024,
          maxPlayers: whole(players),
          ownerNickname: nickname.value,
          eulaAccepted: eula.checked,
        });
        created(id);
      } catch (e) {
        this.error.replaceChildren(errorBox(asFriendly(e)));
      } finally {
        this.form.disabled = false;
      }
    };

    this.form = h(
      "fieldset",
      {},
      field("서버 이름", name),
      field("내 마인크래프트 닉네임", nickname, "허용한 사람만 들어올 수 있습니다. 내 닉네임은 자동으로 허용합니다."),
      h(
        "div",
        { className: "field" },
        h("span", { textContent: "마인크래프트 버전" }),
        h("div", { className: "row" }, this.version, button("목록 다시 받기", () => void this.load())),
        h("small", { textContent: "친구들의 마인크래프트와 같은 버전이어야 합니다." }),
        this.note,
      ),
      h("div", { className: "row" }, field("서버 메모리 (GB)", this.memory), field("최대 인원", players)),
      this.memoryHint,
      h(
        "div",
        { className: "row" },
        h("label", { className: "check" }, eula, "마인크래프트 EULA를 읽었고 동의합니다"),
        button("EULA 읽기", () => void api.openEula()),
      ),
      h("div", {}, button("서버 만들기", () => void submit(), "accent")),
    );
    this.version.ariaLabel = "마인크래프트 버전";
    this.element = h("section", { className: "create" }, h("h1", { textContent: "새 서버 만들기" }), this.form, this.progress, this.error);
    void this.load();
    void api.memoryInfo().then(({ totalGb, recommendedGb }) => {
      this.memory.value = String(recommendedGb);
      const total = totalGb ? `이 PC의 메모리는 ${totalGb}GB입니다. ` : "";
      this.memoryHint.textContent = `${total}게임을 같은 PC에서 켠다면 PC 메모리의 절반 이하를 권장합니다.`;
    });
  }

  update({ creating }: Snapshot) {
    fill(this.progress, creating, () => {
      if (!creating) return [];
      const bar = h("progress", { max: 1 });
      if (creating.fraction !== null) bar.value = creating.fraction;
      return [h("span", { textContent: creating.text }), bar];
    });
  }

  private async load() {
    this.error.replaceChildren();
    try {
      this.versions = await api.versions();
      this.version.replaceChildren(...this.versions.map((v) => h("option", { textContent: v.id, value: v.id })));
      await this.updateNote();
    } catch (e) {
      this.error.replaceChildren(errorBox(asFriendly(e)));
    }
  }

  private async updateNote() {
    const id = this.version.value;
    this.note.textContent = "";
    if (!id) return;
    // 안내 문구일 뿐이라 실패해도 만들기 단계에서 다시 확인한다.
    const note = await api.versionNote(id).catch(() => null);
    if (this.version.value === id) this.note.textContent = note ?? "";
  }
}

/** 비었거나 너무 큰 값은 0으로 보내 앱이 이유를 알려 주게 한다. */
export function whole(input: HTMLInputElement) {
  const value = Math.trunc(input.valueAsNumber);
  return value > 0 && value < 1_000_000 ? value : 0;
}
