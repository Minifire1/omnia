// A fake Anthropic Messages API for the end-to-end suite. The test build of
// OMNIA is pointed at it with OMNIA_E2E_ANTHROPIC_URL (a localhost address;
// the shipped app only ever talks to api.anthropic.com). It records every
// request byte for byte, so a test can compare what was sent with what the
// consent screen showed.

import { createServer } from "node:http";

export const TEST_KEY = "sk-ant-e2e-test-key-6b1d0c";

export async function startMockAnthropic() {
  const requests = [];
  const scripts = [];

  const server = createServer((req, res) => {
    const chunks = [];
    req.on("data", (chunk) => chunks.push(chunk));
    req.on("end", () => {
      const body = Buffer.concat(chunks);
      requests.push({ method: req.method, path: req.url, headers: req.headers, body });
      handle(req, res, body);
    });
  });

  function handle(req, res, body) {
    const json = (status, value) => {
      res.writeHead(status, { "Content-Type": "application/json" });
      res.end(JSON.stringify(value));
    };
    const authorized = req.headers["x-api-key"] === TEST_KEY;
    if (req.method === "HEAD") return json(404, {});
    if (req.method === "GET" && req.url?.startsWith("/v1/models")) {
      return authorized
        ? json(200, { data: [{ id: "claude-opus-5-5", type: "model" }], has_more: false })
        : json(401, { type: "error", error: { type: "authentication_error", message: "invalid x-api-key" } });
    }
    if (req.method !== "POST" || req.url !== "/v1/messages") {
      return json(404, { type: "error", error: { type: "not_found_error", message: "Not found" } });
    }
    if (!authorized) {
      return json(401, { type: "error", error: { type: "authentication_error", message: "invalid x-api-key" } });
    }
    const request = JSON.parse(body.toString("utf8"));
    const content = scripts.shift() ?? ["Hello ", "from the mock Claude."];
    res.writeHead(200, { "Content-Type": "text/event-stream" });
    const event = (type, data) => res.write(`event: ${type}\ndata: ${JSON.stringify({ type, ...data })}\n\n`);
    event("message_start", {
      message: { id: "msg_mock", type: "message", role: "assistant", model: request.model, content: [], usage: { input_tokens: 1200, output_tokens: 1 } },
    });
    event("content_block_start", { index: 0, content_block: { type: "text", text: "" } });
    for (const text of content) event("content_block_delta", { index: 0, delta: { type: "text_delta", text } });
    event("content_block_stop", { index: 0 });
    event("message_delta", { delta: { stop_reason: "end_turn" }, usage: { output_tokens: 300 } });
    event("message_stop", {});
    res.end();
  }

  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const { port } = server.address();
  return {
    url: `http://127.0.0.1:${port}/`,
    /** Requests to /v1/messages: the only ones that carry conversation text. */
    messageRequests: () => requests.filter((r) => r.path === "/v1/messages"),
    requests: () => [...requests],
    script: (content) => scripts.push(content),
    close: () => new Promise((resolve) => server.close(resolve)),
  };
}
