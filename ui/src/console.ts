import { api } from "./api";
import { h } from "./dom";

/** 새 줄이 오면 맨 아래로 따라가는 콘솔. 사용자가 위로 올리면 멈추고, 맨 아래로 내리면 다시 따라간다. */
export class ConsoleView {
  readonly element = h("div", { className: "console", tabIndex: 0, ariaLabel: "서버 콘솔" });
  private next = 0;
  private following = true;
  private lastTop = 0;
  private running = false;
  private again = false;

  constructor(private readonly id: string) {
    this.element.onscroll = () => {
      const { scrollTop, clientHeight, scrollHeight } = this.element;
      // 오류 안내로 칸이 줄어 바닥에서 멀어진 것은, 사용자가 위로 올린 것이 아니다.
      if (scrollTop + clientHeight >= scrollHeight - 2) this.following = true;
      else if (scrollTop < this.lastTop) this.following = false;
      this.lastTop = scrollTop;
    };
    new ResizeObserver(() => this.follow()).observe(this.element);
  }

  /** 마지막으로 받은 줄 다음부터 가져온다. */
  async refresh() {
    if (this.running) {
      this.again = true;
      return;
    }
    this.running = true;
    try {
      do {
        this.again = false;
        const page = await api.console(this.id, this.next);
        const keep = Math.max(0, page.next - page.first - page.lines.length);
        if (keep === 0 && page.lines.length === 0) this.following = true; // 새로 켰다.
        while (this.element.childElementCount > keep) this.element.firstChild!.remove();
        this.element.append(...page.lines.map((line) => h("div", { textContent: line })));
        this.next = page.next;
        this.follow();
      } while (this.again);
    } finally {
      this.running = false;
    }
  }

  private follow() {
    if (this.following) this.element.scrollTop = this.element.scrollHeight;
  }
}
