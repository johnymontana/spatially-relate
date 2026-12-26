/** A single set of panes, inspector and console at every viewport size. */
const narrow = window.matchMedia("(max-width: 980px), (max-height: 520px)");
const sheet = document.querySelector<HTMLElement>(".workspace")!;
const size = document.getElementById("sheet-size")!;
const dock = document.getElementById("dock")!;
const query = document.querySelector<HTMLButtonElement>('[data-tab="query"]')!;
const editor = document.getElementById("console-input")!;
const tabs = [...document.querySelectorAll<HTMLButtonElement>(".tabs button")];

function height(next: string) {
  sheet.dataset.height = next;
  size.textContent = next === "half" ? "Expand" : next === "large" ? "Hide" : "Show";
  size.setAttribute("aria-expanded", String(next !== "small"));
}

export function openSheet(name: string) {
  sheet.dataset.active = name;
  if (sheet.dataset.height === "small") height("half");
  if (name === "query") dock.classList.remove("collapsed");
}

export function attachSheet(resizeMap: () => void, recenter: () => void) {
  height("half");
  document.getElementById("recenter")!.onclick = recenter;
  size.onclick = () => height(
    sheet.dataset.height === "half" ? "large" : sheet.dataset.height === "large" ? "small" : "half"
  );
  new ResizeObserver(resizeMap).observe(document.getElementById("viewport")!);
  narrow.onchange = () => {
    if (!narrow.matches && sheet.dataset.active === "query") {
      const restore = document.activeElement === editor || document.activeElement === query;
      tabs[0].click();
      if (restore) editor.focus();
    }
    if (narrow.matches && dock.contains(document.activeElement)) query.click();
  };

  // The keyboard can shrink the visual viewport without changing layout
  // height. Keep the focused field inside the scrollable sheet on both.
  function resize() {
    const view = window.visualViewport;
    if (view && view.scale === 1) {
      document.body.style.setProperty("--visible-height", view.height + "px");
    }
    if (narrow.matches && document.activeElement?.matches("textarea, input, select")) {
      const field = document.activeElement;
      requestAnimationFrame(() => field.scrollIntoView({block: "nearest", inline: "nearest"}));
    }
  }
  window.visualViewport?.addEventListener("resize", resize);
  resize();

  for (const tab of tabs) {
    const pane = tab === query ? dock : document.querySelector<HTMLElement>('[data-pane="' + tab.dataset.tab + '"]')!;
    pane.id ||= "pane-" + tab.dataset.tab;
    tab.id = "tab-" + tab.dataset.tab;
    tab.setAttribute("aria-controls", pane.id);
    pane.setAttribute("aria-labelledby", tab.id);
    if (pane !== dock) pane.setAttribute("role", "tabpanel");
    tab.onkeydown = e => {
      const visible = tabs.filter(t => t.offsetWidth);
      const index = visible.indexOf(tab);
      const target = e.key === "ArrowRight" ? index + 1 : e.key === "ArrowLeft" ? index - 1 :
        e.key === "Home" ? 0 : e.key === "End" ? visible.length - 1 : null;
      if (target == null) return;
      e.preventDefault();
      const next = visible[(target + visible.length) % visible.length];
      next.focus();
      next.click();
    };
  }
  sheet.addEventListener("keydown", e => {
    if (narrow.matches && e.key === "Escape" && (e.target as Element).closest(".pane, #dock")) {
      height("small");
      size.focus();
    }
  });
}
