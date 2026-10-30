// One full index of the corpus, in its own Worker: per transcript, the fields the Claude reader
// takes for a row (first prompt as title, cwd, turn count, first and last timestamps).
self.onmessage = (e: MessageEvent) => {
  const { files, mode } = e.data as { files: string[]; mode: string };
  const t = performance.now();
  const dec = new TextDecoder();
  let sessions = 0, turns = 0, project = "";
  for (const f of files) {
    const text = dec.decode(Deno.readFileSync(f));
    let n = 0, title = "", cwd = "", first = "", last = "";
    let start = 0;
    while (start < text.length) {
      let end = text.indexOf("\n", start);
      if (end < 0) end = text.length;
      const line = text.slice(start, end);
      start = end + 1;
      if (!line) continue;
      if (mode === "skip" && line.includes('"toolUseResult"')) {
        // Only the timestamp is wanted from a tool-result line: take it without parsing the rest.
        const i = line.indexOf('"timestamp":"');
        if (i >= 0) last = line.slice(i + 13, line.indexOf('"', i + 13));
        continue;
      }
      const j = JSON.parse(line);
      if (!first) first = j.timestamp;
      last = j.timestamp;
      if (!cwd) cwd = j.cwd;
      if (j.type === "user" && typeof j.message?.content === "string") {
        n++;
        if (!title) title = j.message.content;
      }
    }
    sessions++;
    turns = n;
    project = cwd.split("/").pop() ?? "";
  }
  self.postMessage({ secs: (performance.now() - t) / 1000, sessions, turns, project });
};
