const result = document.querySelector("output");
const worker = new Worker(new URL("./worker.js", import.meta.url), { type: "module" });
worker.onmessage = ({ data }) => {
  result.textContent = data.error ?? (data.names.join(", ") || "No neighbours");
  worker.terminate();
};
worker.onerror = event => {
  result.textContent = "Cannot start the worker. " + event.message;
  worker.terminate();
};
