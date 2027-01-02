import { asFriendly, type Friendly } from "./api";

type Child = Node | string | null | undefined | false;
type Props<K extends keyof HTMLElementTagNameMap> = Partial<Omit<HTMLElementTagNameMap[K], "style">>;

/** 글자는 항상 텍스트로 넣으므로 서버 로그나 이름에 섞인 태그가 실행되지 않는다. */
export function h<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Props<K> = {},
  ...children: Child[]
): HTMLElementTagNameMap[K] {
  const element = document.createElement(tag);
  Object.assign(element, props);
  element.append(...children.filter((c): c is Node | string => !!c));
  return element;
}

export const button = (text: string, onclick: () => void, className = "") =>
  h("button", { type: "button", textContent: text, onclick, className });

/** 마지막으로 그린 내용. 가린 주소가 문서에 남지 않게 요소의 속성으로 두지 않는다. */
const drawn = new WeakMap<HTMLElement, string>();

/** 바뀌었을 때만 다시 그려 선택 영역과 초점을 지킨다. */
export function fill(parent: HTMLElement, key: unknown, draw: () => Child[]) {
  const next = JSON.stringify(key);
  if (drawn.get(parent) === next) return;
  drawn.set(parent, next);
  parent.replaceChildren(...draw().filter((c): c is Node | string => !!c));
}

export const errorBox = (error: Friendly) =>
  h("div", { className: "error", role: "alert" }, h("strong", { textContent: error.cause }), h("span", { textContent: error.fix }));

export function field(label: string, input: HTMLElement, hint?: string) {
  return h("label", { className: "field" }, h("span", { textContent: label }), input, hint && h("small", { textContent: hint }));
}

interface DialogOptions {
  title: string;
  accept: string;
  body: Node[];
  /** 위험한 일이면 Enter를 눌러도 취소된다. */
  dangerous?: boolean;
  /** 실패하면 창을 닫지 않고 이유를 보여 준다. */
  onAccept: () => Promise<unknown>;
}

export function showDialog({ title, accept, body, dangerous, onAccept }: DialogOptions) {
  const error = h("div");
  const ok = h("button", { type: dangerous ? "button" : "submit", textContent: accept, className: dangerous ? "danger" : "accent" });
  const cancel = button("취소", () => dialog.close());
  const run = async () => {
    ok.disabled = true;
    error.replaceChildren();
    try {
      await onAccept();
      dialog.close();
    } catch (e) {
      error.replaceChildren(errorBox(asFriendly(e)));
    } finally {
      ok.disabled = false;
    }
  };
  const form = h("form", { noValidate: true }, h("h2", { textContent: title }), ...body, error, h("div", { className: "actions" }, ok, cancel));
  form.onsubmit = (e) => {
    e.preventDefault();
    if (!dangerous) void run();
  };
  if (dangerous) ok.onclick = () => void run();
  const dialog = h("dialog", {}, form);
  dialog.onclose = () => dialog.remove();
  document.body.append(dialog);
  dialog.showModal();
  const first = form.querySelector("input");
  if (first && !dangerous) {
    first.focus();
    first.select();
  } else {
    cancel.focus();
  }
}

/** 누른 뒤에도 남아 있는 창. 닫으면 `onclose`를 부른다. */
export function showPanel(title: string, body: Node[], onclose: () => void) {
  const close = button("닫기", () => dialog.close());
  const dialog = h("dialog", { className: "panel" }, h("h2", { textContent: title }), ...body, h("div", { className: "actions" }, close));
  dialog.onclose = () => {
    dialog.remove();
    onclose();
  };
  document.body.append(dialog);
  dialog.showModal();
  return dialog;
}

export type MenuItem = { text: string; run: () => void; disabled?: boolean; key?: string } | "line";

export function showMenu(x: number, y: number, items: MenuItem[]) {
  document.querySelector(".menu")?.remove();
  const menu = h("div", { className: "menu", role: "menu", tabIndex: -1 });
  const close = () => {
    menu.remove();
    removeEventListener("pointerdown", outside, true);
    removeEventListener("blur", close);
    removeEventListener("resize", close);
  };
  const outside = (e: Event) => {
    if (!menu.contains(e.target as Node)) close();
  };
  for (const item of items) {
    if (item === "line") {
      menu.append(h("hr"));
      continue;
    }
    const entry = h(
      "button",
      { type: "button", role: "menuitem", disabled: item.disabled ?? false },
      h("span", { textContent: item.text }),
      item.key && h("kbd", { textContent: item.key }),
    );
    entry.onclick = () => {
      close();
      item.run();
    };
    menu.append(entry);
  }
  menu.onkeydown = (e) => {
    e.stopPropagation();
    if (e.key === "Escape" || e.key === "Tab") return close();
    const step = { ArrowDown: 1, ArrowUp: -1 }[e.key];
    if (!step) return;
    e.preventDefault();
    const entries = [...menu.querySelectorAll<HTMLButtonElement>("button:enabled")];
    const at = entries.indexOf(document.activeElement as HTMLButtonElement);
    entries.at(at < 0 ? (step > 0 ? 0 : -1) : (at + step) % entries.length)?.focus();
  };
  document.body.append(menu);
  menu.style.left = `${Math.max(0, Math.min(x, innerWidth - menu.offsetWidth - 4))}px`;
  menu.style.top = `${Math.max(0, Math.min(y, innerHeight - menu.offsetHeight - 4))}px`;
  menu.focus();
  addEventListener("pointerdown", outside, true);
  addEventListener("blur", close);
  addEventListener("resize", close);
}
