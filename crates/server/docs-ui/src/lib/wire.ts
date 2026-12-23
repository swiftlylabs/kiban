
export const grpcCodes = [
  "OK", "CANCELLED", "UNKNOWN", "INVALID_ARGUMENT", "DEADLINE_EXCEEDED", "NOT_FOUND", "ALREADY_EXISTS", "PERMISSION_DENIED",
  "RESOURCE_EXHAUSTED", "FAILED_PRECONDITION", "ABORTED", "OUT_OF_RANGE", "UNIMPLEMENTED", "INTERNAL", "UNAVAILABLE", "DATA_LOSS", "UNAUTHENTICATED",
]

export type Outcome = {
  http: number
  headers: [string, string][]
  type: string
  body: string
  size: number
  ms: number
  code?: number
  message?: string
  details?: string
}

const utf8 = new TextEncoder()

function frame(flag: number, payload: Uint8Array) {
  const out = new Uint8Array(5 + payload.length)
  out[0] = flag
  new DataView(out.buffer).setUint32(1, payload.length)
  out.set(payload, 5)
  return out
}

const unescape = (s: string) => {
  try {
    return decodeURIComponent(s)
  } catch {
    return s
  }
}

export async function grpcWeb(
  url: string,
  messages: unknown[],
  headers: [string, string][],
  signal: AbortSignal,
  onText: (text: string) => void,
): Promise<Outcome> {
  const started = performance.now()
  const parts = messages.map((m) => frame(0, utf8.encode(JSON.stringify(m))))
  const body = new Uint8Array(parts.reduce((n, p) => n + p.length, 0))
  parts.reduce((at, p) => (body.set(p, at), at + p.length), 0)
  const res = await fetch(url, {
    method: "POST",
    headers: { "Content-Type": "application/grpc-web+json", "X-Grpc-Web": "1", Accept: "application/grpc-web+json", ...Object.fromEntries(headers) },
    body,
    signal,
  })
  const out: Outcome = { http: res.status, headers: [...res.headers.entries()], type: res.headers.get("Content-Type") ?? "", body: "", size: 0, ms: 0 }
  const status = (get: (k: string) => string | null) => {
    const c = get("grpc-status")
    if (c === null) return
    out.code = Number(c)
    out.message = unescape(get("grpc-message") ?? "")
    out.details = get("grpc-status-details-bin") ?? undefined
  }
  status((k) => res.headers.get(k))
  if (!res.ok && out.code === undefined) {
    out.body = await res.text()
    out.size = out.body.length
    out.ms = Math.round(performance.now() - started)
    return out
  }
  const reader = res.body!.getReader()
  const text = new TextDecoder()
  let buf = new Uint8Array(0)
  const got: string[] = []
  for (;;) {
    const { done, value } = await reader.read()
    if (value) {
      out.size += value.length
      const next = new Uint8Array(buf.length + value.length)
      next.set(buf)
      next.set(value, buf.length)
      buf = next
    }
    while (buf.length >= 5) {
      const n = new DataView(buf.buffer, buf.byteOffset).getUint32(1)
      if (buf.length < 5 + n) break
      const payload = text.decode(buf.subarray(5, 5 + n))
      if (buf[0] & 0x80) {
        const trailers = new Map(payload.split("\r\n").filter(Boolean).map((l) => l.split(/:\s*/, 2) as [string, string]))
        out.headers.push(...trailers.entries())
        status((k) => trailers.get(k) ?? null)
      } else {
        got.push(payload)
        onText(pretty(got))
      }
      buf = buf.slice(5 + n)
    }
    if (done) break
  }
  out.body = pretty(got)
  out.ms = Math.round(performance.now() - started)
  if (out.code === undefined) out.code = 2
  return out
}

function pretty(messages: string[]) {
  const parsed = messages.map((m) => {
    try {
      return JSON.parse(m)
    } catch {
      return m
    }
  })
  return JSON.stringify(parsed.length === 1 ? parsed[0] : parsed, null, 2) ?? ""
}

const sessions = new Map<string, string>()

async function rpc(url: string, body: unknown, headers: [string, string][], signal: AbortSignal) {
  const sid = sessions.get(url)
  return fetch(url, {
    method: "POST",
    headers: { "Content-Type": "application/json", Accept: "application/json, text/event-stream", ...(sid ? { "Mcp-Session-Id": sid } : {}), ...Object.fromEntries(headers) },
    body: JSON.stringify(body),
    signal,
  })
}

export async function mcpCall(url: string, tool: string, args: unknown, sessions_: boolean, headers: [string, string][], signal: AbortSignal): Promise<Outcome> {
  const started = performance.now()
  const open = async () => {
    const res = await rpc(url, { jsonrpc: "2.0", id: 0, method: "initialize", params: { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "minato-docs", version: "1" } } }, headers, signal)
    const id = res.headers.get("Mcp-Session-Id")
    if (id) sessions.set(url, id)
    await res.arrayBuffer()
    await rpc(url, { jsonrpc: "2.0", method: "notifications/initialized" }, headers, signal).then((r) => r.arrayBuffer())
  }
  if (sessions_ && !sessions.has(url)) await open()
  const call = () => rpc(url, { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name: tool, arguments: args } }, headers, signal)
  let res = await call()
  if (res.status === 404 && sessions_) {
    sessions.delete(url)
    await res.arrayBuffer()
    await open()
    res = await call()
  }
  let text = await res.text()
  const type = res.headers.get("Content-Type") ?? ""
  if (type.includes("event-stream")) {
    const last = text.split("\n\n").filter((e) => e.includes('"result"') || e.includes('"error"')).pop() ?? ""
    text = last.replace(/^data: ?/gm, "")
  }
  const out: Outcome = { http: res.status, headers: [...res.headers.entries()], type, body: text, size: text.length, ms: Math.round(performance.now() - started) }
  try {
    out.body = JSON.stringify(JSON.parse(text), null, 2)
  } catch {
  }
  return out
}

export function mcpVerdict(o: Outcome): { code: string; ok: boolean } {
  if (o.http >= 400) return { code: String(o.http), ok: false }
  try {
    const m = JSON.parse(o.body)
    if (m.error) return { code: "rpc error", ok: false }
    if (m.result?.isError) return { code: "tool error", ok: false }
    return { code: "ok", ok: true }
  } catch {
    return { code: String(o.http), ok: false }
  }
}
