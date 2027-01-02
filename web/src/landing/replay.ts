import { javascript, cli, credits, liveJavaScript, standaloneJavaScript, liveCli } from "./code";
import { cypher } from "./cypher";
import { verifySnapshot, previewSnapshot } from "../store/queries";
import type { Snapshot } from "./model";
import type { recipe } from "./recipe";

const el = (id: string) => document.getElementById(id)!;
const runtime = new URL(
  import.meta.env.DEV ? "./src/landing/runtime.ts" : "./demo-runtime.js",
  document.baseURI,
);
type Language = "js" | "cli" | "cypher-tab";

// Highlight a bounded prefix only. All input, including feature names,
// is appended as inert text and copied verbatim.
function renderCode(pre: HTMLElement, code: string) {
  const program = code.slice(0, 6000);
  const tokens =
    /\/\/[^\n]*|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|--[a-z-]+|\b(?:const|async|await|function|return|throw|new|if|try|catch|import|set|cd|printf|true|false|UNWIND|AS|MERGE|WITH|MATCH|OPTIONAL|SET|RETURN|WHERE|LIMIT)\b|\b(?:openDemo|fetchSelection|importFile|enrich|route|execute|relate|geo-import|geo-route|geo-enrich|query|build_graph)\b/g;
  pre.replaceChildren();
  let pos = 0;
  for (const m of program.matchAll(tokens)) {
    const span = document.createElement("span");
    const value = m[0];
    span.className = value.startsWith("//")
      ? "comment"
      : /^["']/.test(value)
        ? "literal"
        : value.startsWith("--") ||
            /^(openDemo|fetchSelection|importFile|enrich|route|execute|relate|geo-|query|build_graph)/.test(
              value,
            )
          ? "call"
          : "keyword";
    span.textContent = value;
    pre.append(code.slice(pos, m.index), span);
    pos = m.index + value.length;
  }
  pre.append(code.slice(pos));
  pre.scrollTo(0, 0);
}

export function replay(current: () => { plan: ReturnType<typeof recipe>; snapshot: Snapshot }) {
  const dialog = el("code-dialog") as HTMLDialogElement;
  const pre = el("snippet");
  const instructions = el("instructions");
  const label = el("copy-label");
  const save = el("save") as HTMLButtonElement;
  const language: Language[] = ["js", "cli", "cypher-tab"];
  const input = el("source-mode") as HTMLSelectElement;
  const batch = el("statement") as HTMLSelectElement;
  const previous = el("previous-step") as HTMLButtonElement;
  const next = el("next-step") as HTMLButtonElement;
  const guide = el("aura") as HTMLDetailsElement;
  let source = "",
    mode: Language = "js",
    statements: string[] = [],
    fullScript = "";
  function prepareCypher() {
    const { snapshot, plan } = current();
    const writes = cypher(snapshot);
    const verify = verifySnapshot(snapshot);
    const terms = credits(plan);
    const comments = terms ? "// " + terms.replaceAll("\n", "\n// ") + "\n" : "";
    fullScript = [...writes, comments + verify].map((q) => q + ";").join("\n\n");
    statements = [fullScript, ...writes, verify, previewSnapshot(snapshot)];
    batch.replaceChildren(new Option("All statements", "0"));
    for (const [i, step] of writes.entries()) {
      const title = step.split("\n", 1)[0].replace(/^\/\/ /, "");
      batch.add(new Option(i + 1 + ". " + title, String(i + 1)));
    }
    batch.add(new Option(writes.length + 1 + ". Verify counts", String(writes.length + 1)));
    batch.add(new Option("Preview the graph", String(writes.length + 2)));
  }
  function show(tab: Language) {
    const { plan, snapshot } = current();
    const { release, parcels, parcelRelease } = plan;
    const live = input.value === "live";
    const plain = tab === "cypher-tab";
    mode = tab;
    for (const id of language) el(id).setAttribute("aria-pressed", String(id === tab));
    input.hidden = plain;
    guide.hidden = el("batches").hidden = !plain;
    if (plain) {
      if (!statements.length) prepareCypher();
      previous.disabled = batch.selectedIndex === 0;
      next.disabled = batch.selectedIndex === batch.length - 1;
      source = statements[batch.selectedIndex];
      instructions.textContent =
        "Use an empty database. These statements merge by key and can update existing records. Run all in order, or choose one step at a time.";
      el("expected").textContent =
        snapshot.nodes.length + " nodes and " + snapshot.edges.length + " relationships";
    } else if (tab === "js") {
      source = live ? liveJavaScript(plan) : javascript(plan, runtime.href);
      instructions.textContent = live
        ? "Paste in this page’s console to fetch the selected area again. For a standalone Node.js 22+ script, download and run node spatial-graph.mjs. Query db, then call db.free()."
        : "Paste in this page’s console to import the exact records using the docs WASM runtime. Query db, then call db.free().";
    } else {
      source = live ? liveCli(plan) : cli(plan);
      instructions.textContent =
        (live
          ? "Node.js 22+ fetches the tiles. " + (parcels.length ? "Parcels are included. " : "")
          : "Data is included. ") +
        "Paste into Bash or zsh with Relate 1.7.0 and the ";
      const install = document.createElement("a");
      install.href = "https://github.com/johnymontana/spatially-relate#install-all-eleven-extensions";
      install.target = "_blank";
      install.rel = "noopener noreferrer";
      install.textContent = "spatial extensions installed";
      instructions.append(install, ". The script prints the temporary graph directory.");
    }
    label.textContent = plain && batch.selectedIndex > 0 ? "Copy step" : "Copy code";
    el("save-label").textContent = plain
      ? "Download all"
      : tab === "cli"
        ? "Download .sh"
        : "Download .mjs";
    el("size").textContent =
      "Overture " +
      release +
      (parcels.length ? " · parcels " + parcelRelease : "") +
      " · " +
      Math.ceil(new Blob([source]).size / 1024) + " KB shown";
    el("code-stats").textContent =
      snapshot.nodes.length + " nodes · " + snapshot.edges.length + " relationships";
    renderCode(pre, source);
  }
  el("show-code").onclick = () => {
    input.value = "live";
    guide.open = false;
    show("js");
    dialog.showModal();
    dialog.scrollTop = 0;
  };
  dialog.onclose = () => {
    statements = [];
    source = fullScript = "";
    pre.replaceChildren();
    batch.replaceChildren();
  };
  for (const id of language) el(id).onclick = () => show(id);
  input.onchange = batch.onchange = () => show(mode);
  previous.onclick = () => {
    batch.selectedIndex--;
    show(mode);
  };
  next.onclick = () => {
    batch.selectedIndex++;
    show(mode);
  };
  el("copy").onclick = async () => {
    const text = source;
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      if (text !== source || !dialog.open) return;
      const selection = window.getSelection()!;
      selection.selectAllChildren(pre);
      if (!document.execCommand("copy")) {
        instructions.textContent = "Code selected. Press Ctrl+C or ⌘C to copy, or use Download.";
        return;
      }
      selection.removeAllRanges();
    }
    if (text === source && dialog.open) label.textContent = "Copied!";
  };
  save.onclick = async () => {
    const { plan } = current();
    const text = source;
    const live = input.value === "live";
    const format = mode === "js" ? "mjs" : mode === "cli" ? "sh" : "cypher";
    const saveLabel = el("save-label").textContent;
    save.disabled = true;
    el("save-label").textContent = "Preparing…";
    try {
      const body =
        mode === "cypher-tab"
          ? fullScript
          : !live
            ? text
            : mode === "cli"
              ? liveCli(plan, true)
              : await standaloneJavaScript(plan);
      if (!dialog.open || source !== text) return;
      const a = document.createElement("a");
      a.href = URL.createObjectURL(new Blob([body], { type: "text/plain;charset=utf-8" }));
      a.download = "spatial-graph." + format;
      a.click();
      setTimeout(() => URL.revokeObjectURL(a.href), 1000);
    } catch {
      if (text === source)
        instructions.textContent =
          "Couldn’t prepare the download. Check your connection and retry, or use Copy code.";
    } finally {
      save.disabled = false;
      if (text === source) el("save-label").textContent = saveLabel;
    }
  };
}
