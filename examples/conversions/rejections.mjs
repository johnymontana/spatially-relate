// Write JSON Lines to a caller-selected FileSystemWritableFileStream.
// Keep full summaries (source names, sample values, warnings) off this stream.
export async function saveRejections(graph, file, writable, flags = {}, signal) {
  let offset = 0, previous = 0, total;
  try {
    do {
      signal?.throwIfAborted();
      const inspection = await graph.run("geo-inspect", {
        ...flags, validate:true, full:true, "report-offset":offset,
      }, file, {signal});
      const page = inspection.details?.rejections;
      if (!page?.complete || (total !== undefined && page.total !== total))
        throw Error("Incomplete or changed input. Restart from a fixed local file.");
      total = page.total;
      for (const entry of page.entries) {
        if (entry.row <= previous) throw Error("Out-of-order rejection page");
        previous = entry.row;
        await writable.write(JSON.stringify(entry) + "\n");
      }
      if (page.nextOffset !== null && page.nextOffset <= offset)
        throw Error("Non-advancing rejection page");
      offset = page.nextOffset;
    } while (offset !== null);
    signal?.throwIfAborted();
    await writable.close();
    return total;
  } catch (error) {
    await writable.abort();
    throw error;
  }
}
