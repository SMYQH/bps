type Token = {
  kind: "key" | "string" | "number" | "boolean" | "null";
  text: string;
};
type Part = string | Token;
const maxTokens = 40_000;

// Validate first, then format the original tokens so duplicate keys, escapes
// and large integer IDs survive without a JSON.stringify round trip.
function jsonParts(input: string): Part[] | null {
  const text = input.trim();
  if (!/^[{\["\dtfn-]/.test(text)) return null;
  try {
    JSON.parse(text);
  } catch {
    return null;
  }
  const parts: Part[] = [];
  let indent = "";
  let punctuation = "";
  const tokens = /"|\{\s*\}|\[\s*\]|[{}\[\],:]|[\w.+-]+/g;
  let count = 0;
  for (let match; (match = tokens.exec(text));) {
    let value = match[0];
    // JSON.parse already checked escapes. Scan large strings without regexp backtracking.
    if (value === '"') {
      let end = tokens.lastIndex;
      while (end < text.length && text[end] !== '"')
        end += text[end] === "\\" ? 2 : 1;
      tokens.lastIndex = end + 1;
      value = text.slice(match.index, tokens.lastIndex);
    }
    // Bound indentation and DOM size for unusually deep or dense payloads.
    if (indent.length > 200 || ++count > maxTokens) return null;
    if (value === "{" || value === "[") {
      indent += "  ";
      punctuation += value + "\n" + indent;
    } else if (value === "}" || value === "]") {
      indent = indent.slice(2);
      punctuation += "\n" + indent + value;
    } else if (value.startsWith("{") || value.startsWith("[")) {
      punctuation += value[0] === "{" ? "{}" : "[]";
    } else if (value === "," || value === ":") {
      punctuation += value === "," ? ",\n" + indent : ": ";
    } else {
      if (punctuation) parts.push(punctuation);
      punctuation = "";
      let kind: Token["kind"] = "number";
      if (value.startsWith('"')) {
        kind = /^\s*:/.test(text.slice(match.index + value.length))
          ? "key"
          : "string";
      } else if (value === "null") kind = "null";
      else if (value === "true" || value === "false") kind = "boolean";
      parts.push({ kind, text: value });
    }
  }
  if (punctuation) parts.push(punctuation);
  return parts;
}

export function parseMessage(raw: string) {
  // Local captures use a full HTTP head. Upstream failures use a single
  // status line and can include multiple attempts separated by blank lines.
  const envelope =
    raw.match(
      /^(?:POST \S+ HTTP\/|HTTP\/)[\s\S]*?\r?\n\r?\n|^(?:HTTP \d{3}|WebSocket \d{4})\r?\n/,
    )?.[0] ?? "";
  const head = envelope.trimEnd();
  const body = raw.slice(envelope.length);
  const json = jsonParts(body);
  if (json) return { head, json: true, parts: json };
  if (!body.includes("\n") && !body.startsWith("data:"))
    return { head, json: false, parts: [body] };

  // The bridge emits one JSON value per WebSocket frame or SSE data line.
  const parts: Part[] = [];
  for (const line of body.split("\n", maxTokens + 1)) {
    if (parts.length) parts.push("\n");
    const prefix = line.match(/^data: */)?.[0] ?? "";
    const data = line.slice(prefix.length);
    const frame = (prefix || /^\s*[{\[]/.test(data)) && jsonParts(data);
    if (frame) {
      if (prefix) parts.push(prefix);
      parts.push(...frame);
    } else {
      parts.push(line);
    }
    if (parts.length > maxTokens) return { head, json: false, parts: [body] };
  }
  return { head, json: false, parts };
}
