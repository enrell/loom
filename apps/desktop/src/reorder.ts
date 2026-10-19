// Drag-to-reorder for `.grid-row[data-drag]` rows inside a scrolling
// container, with pointer events (HTML5 drag and drop is taken by the
// window's file drop on Windows). Rows lift and follow the pointer; a line
// shows where they will land; Escape cancels.

export function enableReorder(container: HTMLElement, onMove: (name: string, index: number) => void): void {
  container.style.position = "relative";
  container.addEventListener("pointerdown", (down) => {
    if (down.button !== 0) return;
    const target = down.target as HTMLElement;
    const row = target.closest<HTMLElement>(".grid-row[data-drag]");
    if (!row || target.closest(".check, button, input")) return;
    const startY = down.clientY;
    let active = false;
    let line: HTMLElement | null = null;
    let slot = -1;
    let rows: HTMLElement[] = [];
    let scrollTimer = 0;
    let lastY = startY;
    const startScroll = container.scrollTop;

    const begin = () => {
      active = true;
      rows = [...container.querySelectorAll<HTMLElement>(".grid-row[data-drag]")];
      row.classList.add("lifted");
      document.body.classList.add("reordering");
      line = document.createElement("div");
      line.className = "drop-line";
      container.appendChild(line);
      row.setPointerCapture(down.pointerId);
    };

    const update = () => {
      row.style.transform = `translateY(${lastY - startY + container.scrollTop - startScroll}px)`;
      const others = rows.filter((r) => r !== row);
      let i = 0;
      while (i < others.length) {
        const r = others[i].getBoundingClientRect();
        if (lastY < r.top + r.height / 2) break;
        i++;
      }
      slot = i;
      const cr = container.getBoundingClientRect();
      const ref = others[i] ?? others[i - 1];
      if (ref && line) {
        const rr = ref.getBoundingClientRect();
        const y = (others[i] ? rr.top : rr.bottom) - cr.top + container.scrollTop - 1;
        line.style.top = `${y}px`;
      }
    };

    const autoscroll = () => {
      const cr = container.getBoundingClientRect();
      const edge = 40;
      const dy = lastY < cr.top + edge ? -(cr.top + edge - lastY) : lastY > cr.bottom - edge ? lastY - (cr.bottom - edge) : 0;
      if (dy) { container.scrollTop += dy / 3; update(); }
      scrollTimer = requestAnimationFrame(autoscroll);
    };

    const move = (e: PointerEvent) => {
      lastY = e.clientY;
      if (!active) {
        if (Math.abs(e.clientY - startY) < 5) return;
        begin();
        scrollTimer = requestAnimationFrame(autoscroll);
      }
      update();
    };

    const end = (commit: boolean) => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("keydown", key, true);
      cancelAnimationFrame(scrollTimer);
      if (!active) return;
      row.classList.remove("lifted");
      row.style.transform = "";
      document.body.classList.remove("reordering");
      line?.remove();
      // Swallow the click that follows a drag so it doesn't select the row.
      const swallow = (e: Event) => e.stopPropagation();
      container.addEventListener("click", swallow, true);
      setTimeout(() => container.removeEventListener("click", swallow, true));
      const from = rows.indexOf(row);
      if (commit && slot >= 0 && slot !== from) onMove(row.dataset.name ?? "", Number(row.dataset.base ?? 0) + slot);
    };
    const up = () => end(true);
    const key = (e: KeyboardEvent) => { if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); end(false); } };

    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    window.addEventListener("keydown", key, true);
  });
}
