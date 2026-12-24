import { expect, test } from "vitest";
import { parseMessage } from "./message";

test("formats large strings without exhausting the regexp stack", () => {
  const text = "x".repeat(8 * 1024 * 1024);
  const raw = JSON.stringify({ input: text });
  expect(parseMessage(raw).json).toBe(true);
  expect(render("POST /v1/responses HTTP/1.1\r\n\r\n" + raw)).toContain(text);
});

function render(raw: string) {
  return parseMessage(raw)
    .parts.map((part) => (typeof part === "string" ? part : part.text))
    .join("");
}

test("formats nested JSON without rounding IDs or collapsing repeated keys", () => {
  const raw =
    '{"id":9007199254740993,"id":[-1.20e+3,true,false,null,{ },[ ]],"a:b":"\\"x\\n"}';
  expect(render(raw)).toBe(
    '{\n  "id": 9007199254740993,\n  "id": [\n    -1.20e+3,\n    true,\n    false,\n    null,\n    {},\n    []\n  ],\n  "a:b": "\\"x\\n"\n}',
  );
  expect(
    parseMessage(raw).parts.flatMap((p) =>
      typeof p === "string" ? [] : [p.kind],
    ),
  ).toEqual([
    "key",
    "number",
    "key",
    "number",
    "boolean",
    "boolean",
    "null",
    "key",
    "string",
  ]);
});

test("separates local HTTP headers and preserves SSE events and incomplete data", () => {
  const head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream";
  const raw =
    head + '\r\n\r\nevent: delta\ndata: {"text":"你好"}\n\ndata: {"partial":';
  expect(parseMessage(raw).head).toBe(head);
  expect(render(raw)).toBe(
    'event: delta\ndata: {\n  "text": "你好"\n}\n\ndata: {"partial":',
  );
});

test("handles retries, WebSocket close reasons and multiple JSON frames", () => {
  const raw =
    'HTTP 429\n{"retry":3}\n\nWebSocket 1008\n{"error":true}\n{"done":null}';
  expect(parseMessage(raw).head).toBe("HTTP 429");
  expect(render(raw)).toBe(
    '{\n  "retry": 3\n}\n\nWebSocket 1008\n{\n  "error": true\n}\n{\n  "done": null\n}',
  );
  expect(parseMessage("WebSocket 1008\npolicy")).toMatchObject({
    head: "WebSocket 1008",
    parts: ["policy"],
  });
});

test("keeps non-JSON, truncated messages and very deep payloads readable", () => {
  for (const text of [
    "<html>error</html>",
    '{"name":\n[incomplete HTTP error body]',
    "[".repeat(200) + "]".repeat(200),
  ]) {
    expect(parseMessage(text).json).toBe(false);
    expect(render(text)).toBe(text);
  }
});
