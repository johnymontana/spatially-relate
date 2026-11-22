/** The replay script format `examples/tools/dump_replay.py` writes — one
 * `;`-terminated statement per line, `//` comments — parsed once here and
 * shared by the worker (src/worker.ts) and the tour validator
 * (test/tours.validate.mjs). */

/** Statements per `executeScript` call during replay: chunking is what makes
 * load progress reportable. */
export const REPLAY_CHUNK = 25;

/** Split a dumped `.cypher` script into its statements: trim each line, drop
 * the blank ones and the `//` header comments. */
export function parseReplayScript(script: string): string[] {
  return script
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line !== "" && !line.startsWith("//"));
}
