import { createContext, use, useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react"
import { type Op, type Spec, type Tag, groupOperations, resolve } from "@/lib/openapi"
import { type GRPCClientID, type MCPClientID, type Protocols, type RPC, type Tool, grpcClients, mcpClients } from "@/lib/protocols"
import { type ClientID, type Credentials, type Inputs, clients, exampleInputs, serverURLs } from "@/lib/request"

export type Sent = {
  n: number
  opId: string
  proto?: "rest" | "grpc" | "mcp"
  method: string
  path: string
  url: string
  at: number
  status: number
  statusText: string
  code?: string
  ok?: boolean
  ms: number
  size: number
  type: string
  headers: [string, string][]
  body: string
  error?: string
  inputs: Inputs
}

export type Route =
  | { kind: "overview" }
  | { kind: "tag"; tag: Tag }
  | { kind: "op"; op: Op }
  | { kind: "models" }
  | { kind: "model"; name: string }
  | { kind: "history" }
  | { kind: "grpc" }
  | { kind: "rpc"; rpc: RPC }
  | { kind: "mcp" }
  | { kind: "tool"; tool: Tool }

type State = {
  spec: Spec
  protocols: Protocols
  tags: Tag[]
  ops: Op[]
  route: Route
  go: (id: string) => void
  servers: { url: string; description?: string }[]
  server: string
  setServer: (url: string) => void
  client: ClientID
  setClient: (c: ClientID) => void
  grpcClient: GRPCClientID
  setGrpcClient: (c: GRPCClientID) => void
  mcpClient: MCPClientID
  setMcpClient: (c: MCPClientID) => void
  creds: Credentials
  setCred: (scheme: string, field: "token" | "user" | "pass", value: string) => void
  filter: string
  setFilter: (text: string) => void
  draft: (op: Op) => Inputs
  setDraft: (op: Op, inputs: Inputs) => void
  resetDraft: (op: Op) => void
  text: (id: string, fallback: string) => string
  setText: (id: string, text: string) => void
  resetText: (id: string) => void
  history: Sent[]
  record: (entry: Omit<Sent, "n">) => number
  clearHistory: () => void
  focus: number | null
  show: (entry: Sent) => void
}

const Ctx = createContext<State | null>(null)

export const useDocs = () => use(Ctx)!

export const stored = (key: string) => {
  try {
    return localStorage.getItem(key)
  } catch {
    return null
  }
}

export const remember = (key: string, value: string) => {
  try {
    localStorage.setItem(key, value)
  } catch {
  }
}

const hashOf = () => decodeURIComponent(location.hash.slice(1))

export const hrefOf = (id: string) => `#${encodeURIComponent(id).replace(/%2F/g, "/")}`

function parse(hash: string, tags: Tag[], ops: Op[], p: Protocols): Route {
  const [kind, ...rest] = hash.split("/")
  const name = rest.join("/")
  switch (kind) {
    case "op": {
      const op = ops.find((o) => o.id === hash)
      if (op) return { kind: "op", op }
      break
    }
    case "tag": {
      const tag = tags.find((t) => t.name === name)
      if (tag) return { kind: "tag", tag }
      break
    }
    case "model":
      return { kind: "model", name }
    case "models":
      return { kind: "models" }
    case "history":
      return { kind: "history" }
    case "grpc": {
      if (!p.grpc) break
      if (!name) return { kind: "grpc" }
      const rpc = p.grpc.methods.find((m) => m.name === name)
      if (rpc) return { kind: "rpc", rpc }
      break
    }
    case "mcp": {
      if (!p.mcp) break
      if (!name) return { kind: "mcp" }
      const tool = p.mcp.tools.find((t) => t.name === name)
      if (tool) return { kind: "tool", tool }
      break
    }
  }
  return { kind: "overview" }
}

function initial(spec: Spec, op: Op): Inputs {
  const inputs = exampleInputs(spec, op)
  for (const p of op.parameters ?? [])
    if ((p.in === "query" || p.in === "header") && !(p.name in inputs[p.in])) inputs[p.in][p.name] = ""
  return inputs
}

const pick = <T extends { id: string }>(list: readonly T[], saved: string | null, fallback: T["id"]) =>
  (list.some((c) => c.id === saved) ? saved : fallback) as T["id"]

export function DocsProvider({ spec, protocols, children }: { spec: Spec; protocols: Protocols; children: ReactNode }) {
  const tags = useMemo(() => groupOperations(spec), [spec])
  const ops = useMemo(() => [...new Map(tags.flatMap((t) => t.ops).map((o) => [o.id, o])).values()], [tags])
  const servers = useMemo(() => serverURLs(spec), [spec])
  const [hash, setHash] = useState(hashOf)
  const [server, setServer] = useState(servers[0].url)
  const [client, setClientState] = useState<ClientID>(() => pick(clients, stored("minato-docs-client"), "shell") as ClientID)
  const [grpcClient, setGrpcClientState] = useState<GRPCClientID>(() => pick(grpcClients, stored("minato-docs-grpc"), "grpcurl"))
  const [mcpClient, setMcpClientState] = useState<MCPClientID>(() => pick(mcpClients, stored("minato-docs-mcp"), "claude"))
  const [creds, setCreds] = useState<Credentials>({})
  const [filter, setFilter] = useState("")
  const [drafts, setDrafts] = useState<Record<string, Inputs>>({})
  const [texts, setTexts] = useState<Record<string, string>>({})
  const [history, setHistory] = useState<Sent[]>([])
  const [focus, setFocus] = useState<number | null>(null)
  const counter = useRef(0)

  useEffect(() => {
    const onHash = () => setHash(hashOf())
    window.addEventListener("hashchange", onHash)
    return () => window.removeEventListener("hashchange", onHash)
  }, [])

  const route = useMemo(() => parse(hash, tags, ops, protocols), [hash, tags, ops, protocols])

  const go = useCallback((id: string) => {
    const next = hrefOf(id)
    if (location.hash !== next) location.hash = next
  }, [])

  const setClient = useCallback((c: ClientID) => {
    setClientState(c)
    remember("minato-docs-client", c)
  }, [])
  const setGrpcClient = useCallback((c: GRPCClientID) => {
    setGrpcClientState(c)
    remember("minato-docs-grpc", c)
  }, [])
  const setMcpClient = useCallback((c: MCPClientID) => {
    setMcpClientState(c)
    remember("minato-docs-mcp", c)
  }, [])
  const setCred = useCallback(
    (scheme: string, field: "token" | "user" | "pass", value: string) =>
      setCreds((c) => ({ ...c, [scheme]: { ...c[scheme], [field]: value } })),
    [],
  )

  const examples = useMemo(() => new Map(ops.map((o) => [o.id, initial(spec, o)])), [spec, ops])
  const draft = useCallback((op: Op) => drafts[op.id] ?? examples.get(op.id)!, [drafts, examples])
  const setDraft = useCallback((op: Op, inputs: Inputs) => setDrafts((d) => ({ ...d, [op.id]: inputs })), [])
  const resetDraft = useCallback(
    (op: Op) =>
      setDrafts((d) => {
        const { [op.id]: _, ...rest } = d
        return rest
      }),
    [],
  )
  const text = useCallback((id: string, fallback: string) => texts[id] ?? fallback, [texts])
  const setText = useCallback((id: string, value: string) => setTexts((t) => ({ ...t, [id]: value })), [])
  const resetText = useCallback(
    (id: string) =>
      setTexts((t) => {
        const { [id]: _, ...rest } = t
        return rest
      }),
    [],
  )

  const record = useCallback((entry: Omit<Sent, "n">) => {
    const n = ++counter.current
    setHistory((h) => [{ ...entry, n }, ...h].slice(0, 100))
    setFocus(n)
    return n
  }, [])
  const clearHistory = useCallback(() => {
    setHistory([])
    setFocus(null)
  }, [])
  const show = useCallback(
    (entry: Sent) => {
      const op = ops.find((o) => o.id === entry.opId)
      if (op) setDrafts((d) => ({ ...d, [op.id]: entry.inputs }))
      else setTexts((t) => ({ ...t, [entry.opId]: entry.inputs.body }))
      setFocus(entry.n)
      go(entry.opId)
    },
    [ops, go],
  )

  const value = useMemo(
    () => ({
      spec, protocols, tags, ops, route, go, servers, server, setServer, client, setClient, grpcClient, setGrpcClient, mcpClient, setMcpClient,
      creds, setCred, filter, setFilter, draft, setDraft, resetDraft, text, setText, resetText, history, record, clearHistory, focus, show,
    }),
    [spec, protocols, tags, ops, route, go, servers, server, client, setClient, grpcClient, setGrpcClient, mcpClient, setMcpClient, creds, setCred, filter, draft, setDraft, resetDraft, text, setText, resetText, history, record, clearHistory, focus, show],
  )
  return <Ctx value={value}>{children}</Ctx>
}

export function usedBy(ops: Op[], name: string) {
  const needle = `"$ref":"#/components/schemas/${name}"`
  return ops.filter((o) => JSON.stringify(o).includes(needle))
}

export function kindOf(spec: Spec, name: string) {
  const s = resolve(spec, { $ref: `#/components/schemas/${name}` })
  if (s.enum) return "enum"
  if (s.type === "array") return "list"
  return s.properties ? "object" : (Array.isArray(s.type) ? s.type.join(" | ") : s.type) ?? "any"
}
