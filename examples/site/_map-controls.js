// Only one frame owns a WebGL context at a time. Unload releases its widget manager too.
let active;
for (const section of document.querySelectorAll(".notebook-map")) {
  const button = section.querySelector("button");
  const status = section.querySelector('[role="status"]');
  const title = button.textContent.slice("Load map · ".length);
  const hint = status.textContent;
  let frame, timer;
  function close() {
    clearInterval(timer);
    frame?.remove();
    frame = undefined;
    button.textContent = "Load map · " + title;
    button.setAttribute("aria-expanded", "false");
    status.textContent = hint;
    active = undefined;
  }
  button.addEventListener("click", () => {
    if (frame) return close();
    active?.();
    active = close;
    button.textContent = "Unload map · " + title;
    button.setAttribute("aria-expanded", "true");
    status.textContent = "Loading map…";
    frame = document.createElement("iframe");
    frame.title = title;
    frame.src = section.dataset.src;
    frame.width = "100%";
    frame.height = "570";
    section.append(frame);
    const started = performance.now();
    timer = setInterval(() => {
      const canvas = frame.contentDocument?.querySelector("canvas");
      if (canvas?.width && canvas.height) {
        clearInterval(timer);
        status.textContent = "Drag to pan. Use the layer controls to compare features.";
      } else if (performance.now() - started > 20000) {
        close();
        status.textContent = "Map unavailable. Read the static figure and table above, or retry.";
      }
    }, 200);
  });
}
