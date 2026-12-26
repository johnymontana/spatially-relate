import sample from "./assets.csv?raw";

const ui = id => document.getElementById(id);
let worker, download;

function controls({ busy = false, ready = false, cancellable = false } = {}) {
  ui("inputs").disabled = busy;
  ui("plan").disabled = busy || !!worker;
  ui("close").disabled = busy || !worker;
  ui("cancel").disabled = !cancellable;
  for (const id of ["run", "fault", "queue"]) ui(id).disabled = !ready;
}

function reset(message) {
  worker?.terminate();
  worker = undefined;
  if (download) URL.revokeObjectURL(download);
  download = undefined;
  ui("download").hidden = true;
  ui("download").removeAttribute("href");
  ui("events").replaceChildren();
  ui("state").textContent = message;
  ui("run").textContent = "Execute";
  controls();
}

ui("inputs").oninput = () => reset("Inputs changed. Plan again.");
ui("plan").onclick = () => {
  for (const input of ui("inputs").querySelectorAll("input")) if (!input.reportValidity()) return;
  worker = new Worker(new URL("./recovery.worker.js", import.meta.url), { type: "module" });
  worker.onerror = event => reset("Worker error. " + event.message);
  worker.onmessage = ({ data }) => {
    if (data.line) {
      const item = document.createElement("li");
      item.textContent = data.line;
      ui("events").append(item);
      ui("events").scrollTop = ui("events").scrollHeight;
      return;
    }
    if (data.closed) return reset(data.message);
    ui("state").textContent = data.message + " · " + data.windows + " checked windows · " +
      data.sent + " rows committed" + (data.ready ? " · next offset " + data.offset : "");
    if (data.out) {
      download = URL.createObjectURL(new Blob([data.out], { type: "application/geo+json" }));
      ui("download").href = download;
      ui("download").hidden = false;
    }
    ui("run").textContent = data.windows || data.sent ? "Resume" : "Execute";
    controls(data);
  };
  controls({ busy: true });
  ui("state").textContent = "Planning…";
  worker.postMessage({
    action: "plan", file: ui("file").files[0] ?? new File([sample], "assets.csv"),
    east: ui("east").checked,
    limits: { maxTransferBytes: ui("transfer").valueAsNumber,
      maxDecodedBytes: ui("decoded").valueAsNumber, maxFeatures: ui("features").valueAsNumber }
  });
};

for (const action of ["run", "queue", "fault", "close", "cancel"]) {
  ui(action).onclick = () => {
    controls({ busy: true, cancellable: action === "run" });
    ui("state").textContent = action === "cancel" ? "Cancelling…" : "Working…";
    worker.postMessage({ action });
  };
}
