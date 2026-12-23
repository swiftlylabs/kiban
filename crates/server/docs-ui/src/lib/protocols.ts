import { type Op, type Requirement, type Schema, type Spec, example, preferredMedia } from "@/lib/openapi"
import { type Credentials } from "@/lib/request"


export type Field = { name: string; json: string; type: string; label?: string; map?: boolean; number: number; note?: string }
export type Message = { name: string; fields: Field[] }
export type Kind = "unary" | "server" | "client" | "bidi"
export type RPC = {
  name: string
  kind: Kind
  route?: string
  operation?: string
  summary?: string
  description?: string
  security?: Requirement[]
  request: string
  response: string
}
export type GRPC = { service: string; package?: string; methods: RPC[]; messages: Message[] }

export type Tool = {
  name: string
  title?: string
  description?: string
  inputSchema: Schema
  outputSchema?: Schema
  annotations?: { readOnlyHint?: boolean }
  route: string
  security?: Requirement[]
}
export type MCP = { path: string; sessions: boolean; tools: Tool[] }

export type Protocols = { grpc?: GRPC; mcp?: MCP }

export const kindLabel: Record<Kind, string> = {
  unary: "Unary",
  server: "Server stream",
  client: "Client stream",
  bidi: "Bidirectional stream",
}

export const grpcID = (name: string) => `grpc/${name}`
export const toolID = (name: string) => `mcp/${name}`

export function toolSchema(s?: Schema): Schema | undefined {
  if (!s) return s
  const { $defs: _, ...rest } = s as Schema & { $defs?: unknown }
  return JSON.parse(JSON.stringify(rest).replaceAll("#/$defs/", "#/components/schemas/"))
}


const scalars: Record<string, unknown> = {
  string: "string",
  bytes: "aGVsbG8=",
  bool: true,
  int32: 1,
  int64: 1,
  uint32: 1,
  uint64: 1,
  float: 1.5,
  double: 1.5,
}

export function messageExample(g: GRPC, name: string, seen: string[] = []): Record<string, unknown> {
  const msg = g.messages.find((m) => m.name === name)
  if (!msg || seen.includes(name)) return {}
  const out: Record<string, unknown> = {}
  for (const f of msg.fields) {
    const one = f.type in scalars ? scalars[f.type] : messageExample(g, f.type, [...seen, name])
    out[f.name] = f.map ? { key: one } : f.label === "repeated" ? [one] : one
  }
  return out
}

const protoIdent = (s: string) => s.replace(/[^A-Za-z0-9_]/g, "_").replace(/^(\d)/, "_$1")

export function requestExample(g: GRPC, spec: Spec, rpc: RPC, op?: Op): unknown {
  if (!op) return messageExample(g, rpc.request)
  const out: Record<string, unknown> = {}
  for (const p of op.parameters ?? []) if (p.in === "path" || p.required) out[protoIdent(p.name)] = example(spec, p.schema)
  const media = preferredMedia(op.requestBody?.content)
  if (media && op.requestBody && !media.includes("protobuf") && media !== "application/octet-stream")
    out.body = example(spec, op.requestBody.content[media].schema)
  return out
}

export function responseExample(g: GRPC, spec: Spec, rpc: RPC, op?: Op): unknown {
  const out = messageExample(g, rpc.response)
  if (!op) return out
  const ok = Object.keys(op.responses ?? {}).find((c) => c.startsWith("2"))
  const content = ok ? op.responses![ok].content : undefined
  const media = preferredMedia(content)
  if (media && "body" in out && !media.includes("protobuf") && media !== "text/event-stream" && media !== "application/octet-stream")
    out.body = example(spec, content![media].schema)
  return out
}

export const grpcPath = (g: GRPC, rpc: RPC) => `/${g.service}/${rpc.name}`

const sq = (s: string) => `'${s.replace(/'/g, `'\\''`)}'`

export function authFor(spec: Spec, security: Requirement[] | undefined, creds: Credentials, fill: boolean): [string, string][] {
  const req = (security ?? spec.security ?? []).find((r) => Object.keys(r).length > 0)
  const out: [string, string][] = []
  for (const name of Object.keys(req ?? {})) {
    const s = spec.components?.securitySchemes?.[name]
    const c = creds[name] ?? {}
    if (!s) continue
    if (s.type === "http" && s.scheme?.toLowerCase() === "basic") {
      const v = c.user || c.pass ? btoa(`${c.user ?? ""}:${c.pass ?? ""}`) : fill ? "<credentials>" : ""
      if (v) out.push(["authorization", `Basic ${v}`])
    } else if (s.type === "apiKey") {
      const v = c.token || (fill ? "<api-key>" : "")
      if (v && s.in !== "query" && s.in !== "cookie") out.push([(s.name ?? name).toLowerCase(), v])
    } else {
      const v = c.token || (fill ? "<token>" : "")
      if (v) out.push(["authorization", `Bearer ${v}`])
    }
  }
  return out
}

export const grpcClients = [
  { id: "grpcurl", label: "grpcurl", lib: "reflection", lang: "shell" },
  { id: "go", label: "Go", lib: "grpc-go", lang: "go" },
  { id: "proto", label: "api.proto", lib: "definition", lang: "proto" },
] as const
export type GRPCClientID = (typeof grpcClients)[number]["id"]

export function grpcSample(
  client: GRPCClientID,
  g: GRPC,
  spec: Spec,
  rpc: RPC,
  server: string,
  messages: unknown[],
  creds: Credentials,
): string {
  const u = new URL(server)
  const target = u.host
  const tls = u.protocol === "https:"
  const meta = authFor(spec, rpc.security, creds, true)
  switch (client) {
    case "grpcurl": {
      const lines = [tls ? "grpcurl" : "grpcurl -plaintext"]
      for (const [k, v] of meta) lines.push(`-H ${sq(`${k}: ${v}`)}`)
      const multi = rpc.kind === "client" || rpc.kind === "bidi"
      lines.push(`-d ${sq(messages.map((m) => JSON.stringify(m)).join(multi ? "\n" : ""))}`)
      lines.push(target, `${g.service}/${rpc.name}`)
      return lines.join(" \\\n  ")
    }
    case "go":
      return goSample(g, rpc, target, tls, meta, messages)
    case "proto":
      return protoText(g, rpc)
  }
}

function goSample(g: GRPC, rpc: RPC, target: string, tls: boolean, meta: [string, string][], messages: unknown[]) {
  const svc = g.service.split(".").pop()!
  const creds = tls ? "credentials.NewTLS(&tls.Config{})" : "insecure.NewCredentials()"
  const raw = (m: unknown) => "`" + JSON.stringify(m) + "`"
  const fail = ["if err != nil {", "\tlog.Fatal(err)", "}"]
  const print = (v: string) => `fmt.Println(protojson.Format(${v}))`
  const msg = (m: unknown, v: string) => [
    `${v} := &pb.${rpc.request}{}`,
    `if err := protojson.Unmarshal([]byte(${raw(m)}), ${v}); err != nil {`,
    "\tlog.Fatal(err)",
    "}",
  ]
  const recvAll = ["for {", "\tres, err := stream.Recv()", "\tif err == io.EOF {", "\t\tbreak", "\t}", "\tif err != nil {", "\t\tlog.Fatal(err)", "\t}", `\t${print("res")}`, "}"]
  const sendAll = messages.flatMap((m) => ["{", ...msg(m, "req").map((l) => `\t${l}`), "\tif err := stream.Send(req); err != nil {", "\t\tlog.Fatal(err)", "\t}", "}"])

  const body = [
    `conn, err := grpc.NewClient(${JSON.stringify(target)}, grpc.WithTransportCredentials(${creds}))`,
    ...fail,
    "defer conn.Close()",
    `client := pb.New${svc}Client(conn)`,
    "",
    "ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)",
    "defer cancel()",
  ]
  if (meta.length) body.push(`ctx = metadata.AppendToOutgoingContext(ctx, ${meta.map(([k, v]) => `${JSON.stringify(k)}, ${JSON.stringify(v)}`).join(", ")})`)
  body.push("")
  switch (rpc.kind) {
    case "unary":
      body.push(...msg(messages[0] ?? {}, "req"), `res, err := client.${rpc.name}(ctx, req)`, ...fail, print("res"))
      break
    case "server":
      body.push(...msg(messages[0] ?? {}, "req"), `stream, err := client.${rpc.name}(ctx, req)`, ...fail, ...recvAll)
      break
    case "client":
      body.push(`stream, err := client.${rpc.name}(ctx)`, ...fail, ...sendAll, "res, err := stream.CloseAndRecv()", ...fail, print("res"))
      break
    case "bidi":
      body.push(`stream, err := client.${rpc.name}(ctx)`, ...fail, ...sendAll, "stream.CloseSend()", ...recvAll)
  }
  const std = ["context", "fmt", "log", "time", ...(rpc.kind === "unary" || rpc.kind === "client" ? [] : ["io"]), ...(tls ? ["crypto/tls"] : [])].sort()
  const third = [
    "google.golang.org/grpc",
    tls ? "google.golang.org/grpc/credentials" : "google.golang.org/grpc/credentials/insecure",
    ...(meta.length ? ["google.golang.org/grpc/metadata"] : []),
    "google.golang.org/protobuf/encoding/protojson",
  ]
  return [
    "// pb is the package protoc generates from api.proto.",
    "package main",
    "",
    "import (",
    ...std.map((i) => `\t${JSON.stringify(i)}`),
    "",
    `\tpb "example.com/app/pb"`,
    ...third.map((i) => `\t${JSON.stringify(i)}`),
    ")",
    "",
    "func main() {",
    ...body.map((l) => (l ? `\t${l}` : "")),
    "}",
  ].join("\n")
}

export function protoText(g: GRPC, rpc: RPC): string {
  const used: string[] = []
  const visit = (name: string) => {
    const m = g.messages.find((x) => x.name === name)
    if (!m || used.includes(name)) return
    used.push(name)
    for (const f of m.fields) visit(f.type)
  }
  visit(rpc.request)
  visit(rpc.response)
  const stream = (on: boolean) => (on ? "stream " : "")
  const out = [
    ...(g.package ? [`package ${g.package};`, ""] : []),
    `service ${g.service.split(".").pop()} {`,
    `  rpc ${rpc.name}(${stream(rpc.kind === "client" || rpc.kind === "bidi")}${rpc.request}) returns (${stream(rpc.kind === "server" || rpc.kind === "bidi")}${rpc.response});`,
    "}",
  ]
  for (const name of used) {
    const m = g.messages.find((x) => x.name === name)!
    out.push("", `message ${m.name} {`)
    for (const f of m.fields) {
      const type = f.map ? `map<string, ${f.type}>` : f.type
      const label = f.label ? `${f.label} ` : ""
      out.push(`  ${label}${type} ${f.name} = ${f.number};${f.note ? ` // ${f.note}` : ""}`)
    }
    out.push("}")
  }
  return out.join("\n")
}


export const slug = (s: string) =>
  s
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "") || "api"

export const mcpClients = [
  { id: "claude", label: "Claude Code", lib: "CLI", lang: "shell" },
  { id: "config", label: "Config", lib: "mcp.json", lang: "json" },
  { id: "sdk", label: "TypeScript", lib: "MCP SDK", lang: "javascript" },
  { id: "curl", label: "curl", lib: "JSON-RPC", lang: "shell" },
] as const
export type MCPClientID = (typeof mcpClients)[number]["id"]

export const rpcCall = (tool: string, args: unknown, id = 1) => ({ jsonrpc: "2.0", id, method: "tools/call", params: { name: tool, arguments: args } })

const titleCase = (h: string) => h.replace(/(^|-)./g, (c) => c.toUpperCase())

export function mcpSample(client: MCPClientID, spec: Spec, m: MCP, server: string, tool: Tool | undefined, args: unknown, creds: Credentials): string {
  const url = server + m.path
  const headers = authFor(spec, tool?.security ?? spec.security, creds, true).map(([k, v]) => [titleCase(k), v] as [string, string])
  const name = slug(spec.info.title)
  switch (client) {
    case "claude":
      return [`claude mcp add --transport http ${name} ${url}`, ...headers.map(([k, v]) => `--header ${sq(`${k}: ${v}`)}`)].join(" \\\n  ")
    case "config":
      return JSON.stringify({ mcpServers: { [name]: { type: "http", url, ...(headers.length ? { headers: Object.fromEntries(headers) } : {}) } } }, null, 2)
    case "sdk": {
      const opts = headers.length ? `, {\n  requestInit: { headers: ${JSON.stringify(Object.fromEntries(headers), null, 2).replace(/\n/g, "\n  ")} },\n}` : ""
      const call = tool
        ? `\nconst result = await client.callTool({\n  name: ${JSON.stringify(tool.name)},\n  arguments: ${JSON.stringify(args ?? {}, null, 2).replace(/\n/g, "\n  ")},\n})\nconsole.log(result.structuredContent)`
        : "\nconst { tools } = await client.listTools()\nconsole.log(tools.map((t) => t.name))"
      return [
        `import { Client } from "@modelcontextprotocol/sdk/client/index.js"`,
        `import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js"`,
        "",
        `const client = new Client({ name: "docs-example", version: "1.0.0" })`,
        `await client.connect(new StreamableHTTPClientTransport(new URL(${JSON.stringify(url)})${opts}))`,
        call,
      ].join("\n")
    }
    case "curl": {
      const lines = [`curl ${sq(url)}`, `--header 'Content-Type: application/json'`, `--header 'Accept: application/json, text/event-stream'`]
      for (const [k, v] of headers) lines.push(`--header ${sq(`${k}: ${v}`)}`)
      if (m.sessions) lines.push(`--header 'Mcp-Session-Id: <id from initialize>'`)
      const body = tool ? rpcCall(tool.name, args ?? {}) : { jsonrpc: "2.0", id: 1, method: "tools/list" }
      lines.push(`--data ${sq(JSON.stringify(body))}`)
      return lines.join(" \\\n  ")
    }
  }
}
