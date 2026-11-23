/** The replay script format `examples/tools/dump_replay.py` writes — one
 * `;`-terminated statement per line, `//` comments — parsed and replayed once
 * here and shared by the worker (src/worker.ts) and the tour validator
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

/** Replay parsed statements into the store through `executeScript`, chunk by
 * chunk; `onProgress(done, total)` fires after each chunk. Throws on the
 * first failing statement; returns the number of statements run. */
export function replayStatements(
  db: { executeScript: (cypher: string, params: null) => Iterable<string> },
  statements: string[],
  onProgress?: (done: number, total: number) => void,
): number {
  let done = 0;
  for (let i = 0; i < statements.length; i += REPLAY_CHUNK) {
    const chunk = statements.slice(i, i + REPLAY_CHUNK).join("\n");
    // executeScript stops after the first error, returning one envelope per
    // statement it ran — so an envelope carrying an error is always last.
    for (const wire of db.executeScript(chunk, null)) {
      const env = JSON.parse(wire) as { error: string | null };
      if (env.error) {
        throw new Error(`replay statement ${done + 1} failed: ${env.error}`);
      }
      done += 1;
    }
    onProgress?.(done, statements.length);
  }
  return done;
}
