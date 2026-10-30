// speed_worker.ts's index, with every file fetched through the host instead of read directly.
// This Worker has no permissions at all.
let pending: ((m: any) => void) | null = null;

self.onmessage = async (e: MessageEvent) => {
  const m = e.data;
  if (!m.start) {
    pending!(m);
    return;
  }
  const t = performance.now();
  const dec = new TextDecoder();
  let sessions = 0, turns = 0, project = "";
  for (let f = 0; f < m.n; f++) {
    const reply: any = await new Promise((resolve) => {
      pending = resolve;
      self.postMessage({ id: f, file: f });
    });
    const text: string = reply.text ?? dec.decode(reply.bytes);
    let n = 0, title = "", cwd = "", first = "", last = "";
    let start = 0;
    while (start < text.length) {
      let end = text.indexOf("\n", start);
      if (end < 0) end = text.length;
      const line = text.slice(start, end);
      start = end + 1;
      if (!line) continue;
      if (m.mode === "skip" && line.includes('"toolUseResult"')) {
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
  self.postMessage({ done: true, secs: (performance.now() - t) / 1000, sessions, turns, project });
};
