// A fake Ollama server for the end-to-end suite. CI has no Ollama (and no
// GPU), so the app is pointed at this instead. It implements the three
// endpoints OMNIA uses and lets each test script the next chat reply.

import { createServer } from "node:http";

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

export async function startMockOllama({ models = ["qwen3:8b", "llama3.2:3b"] } = {}) {
  const scripts = [];
  const chatRequests = [];
  // Title requests (no thinking, a few tokens) are kept apart so they never
  // take a test's scripted reply. With no title queued the answer is empty,
  // and the app keeps the title taken from the first message.
  const titles = [];
  const titleRequests = [];
  let abandonedReplies = 0;

  const server = createServer((req, res) => {
    let body = "";
    req.setEncoding("utf8");
    req.on("data", (chunk) => {
      body += chunk;
    });
    req.on("end", () => {
      void handle(req, res, body);
    });
  });

  async function handle(req, res, body) {
    const json = (status, value) => {
      res.writeHead(status, { "Content-Type": "application/json" });
      res.end(JSON.stringify(value));
    };
    if (req.method === "GET" && req.url === "/api/version") return json(200, { version: "0.0.0-mock" });
    if (req.method === "GET" && req.url === "/api/tags") {
      return json(200, {
        models: models.map((name) => ({
          name,
          model: name,
          size: 5_200_000_000,
          details: { parameter_size: "8.2B", quantization_level: "Q4_K_M" },
        })),
      });
    }
    if (req.method !== "POST" || req.url !== "/api/chat") return json(404, { error: "404 page not found" });

    const request = JSON.parse(body);
    const naming = request.think === false;
    (naming ? titleRequests : chatRequests).push(request);
    const script = naming ? { content: [titles.shift() ?? ""] } : (scripts.shift() ?? { content: ["Hello ", "from the mock."] });
    // Like a model still loading: nothing at all, not even headers.
    await sleep(script.loadMs ?? 0);
    if (script.missing) return json(404, { error: `model '${request.model}' not found` });

    res.writeHead(200, { "Content-Type": "application/x-ndjson" });
    const line = (value) => res.write(`${JSON.stringify({ model: request.model, ...value })}\n`);
    let hungUp = false;
    res.on("close", () => {
      if (!res.writableFinished) hungUp = true;
    });
    for (const t of script.thinking ?? []) {
      line({ message: { role: "assistant", content: "", thinking: t }, done: false });
      await sleep(script.delayMs ?? 0);
    }
    for (const c of script.content ?? []) {
      if (hungUp) break;
      line({ message: { role: "assistant", content: c }, done: false });
      await sleep(script.delayMs ?? 0);
    }
    if (hungUp) {
      abandonedReplies += 1;
      return;
    }
    line({
      message: { role: "assistant", content: "" },
      done: true,
      done_reason: script.doneReason ?? "stop",
      eval_count: 30,
      eval_duration: 1_000_000_000,
    });
    res.end();
  }

  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const { port } = server.address();
  return {
    url: `http://127.0.0.1:${port}`,
    /**
     * Behaviour of the next chat request: { content, thinking, delayMs, loadMs, doneReason } or { missing: true }.
     * doneReason "length" ends the reply at its token limit; loadMs waits before answering at all.
     */
    script: (s) => scripts.push(s),
    chatRequests,
    /** The title the model gives the next conversation it names. */
    nameNext: (title) => titles.push(title),
    titleRequests,
    abandonedReplies: () => abandonedReplies,
    close: () =>
      new Promise((resolve) => {
        server.closeAllConnections();
        server.close(resolve);
      }),
  };
}
