import { useEffect, useMemo, useRef, useState } from "react"
import { ArrowRightIcon, ChevronRightIcon, DownloadIcon, LockIcon, ZapIcon } from "lucide-react"
import { cn } from "@/lib/utils"
import { example, resolve } from "@/lib/openapi"
import {
  type Kind,
  type RPC,
  type Tool,
  grpcClients,
  grpcID,
  grpcPath,
  grpcSample,
  kindLabel,
  mcpClients,
  mcpSample,
  authFor,
  requestExample,
  responseExample,
  toolID,
  toolSchema,
} from "@/lib/protocols"
import { type Inputs } from "@/lib/request"
import { type Sent, hrefOf, useDocs } from "@/lib/state"
import { grpcCodes, grpcWeb, mcpCall, mcpVerdict } from "@/lib/wire"
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { ButtonGroup } from "@/components/ui/button-group"
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card"
import { CodeBlockCopyButton } from "@/components/ui/code-block"
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible"
import { Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty"
import { Item, ItemActions, ItemContent, ItemDescription, ItemGroup, ItemMedia, ItemTitle } from "@/components/ui/item"
import { Pagination, PaginationContent, PaginationItem, PaginationNext, PaginationPrevious } from "@/components/ui/pagination"
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "@/components/ui/resizable"
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table"
import { Textarea } from "@/components/ui/textarea"
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group"
import { AuthFields } from "@/components/auth"
import { Code, KindBadge, Markdown, Path, ToolBadge } from "@/components/bits"
import { ConsoleShell, Live, RequestBar, Response, Section } from "@/components/console"
import { Split } from "@/components/operation"
import { Page } from "@/components/pages"
import { SchemaBody } from "@/components/schema"

const noInputs = (body: string): Inputs => ({ path: {}, query: {}, header: {}, body, form: {} })

function useCall(id: string) {
  const { history, focus, record } = useDocs()
  const [live, setLive] = useState<{ body: string } | null>(null)
  const abort = useRef<AbortController | null>(null)
  useEffect(() => () => abort.current?.abort(), [])
  const entry = history.find((h) => h.n === focus && h.opId === id) ?? history.find((h) => h.opId === id)

  async function run(
    base: Pick<Sent, "proto" | "method" | "path" | "url" | "inputs">,
    call: (signal: AbortSignal, partial: (body: string) => void) => Promise<Pick<Sent, "status" | "statusText" | "code" | "ok" | "ms" | "size" | "type" | "headers" | "body">>,
  ) {
    abort.current?.abort()
    const ctl = new AbortController()
    abort.current = ctl
    const started = performance.now()
    setLive({ body: "" })
    try {
      record({ ...base, opId: id, at: Date.now(), ...(await call(ctl.signal, (body) => setLive({ body }))) })
    } catch (e) {
      record({
        ...base, opId: id, at: Date.now(), status: 0, statusText: "", ms: Math.round(performance.now() - started), size: 0, type: "", headers: [], body: "",
        error: ctl.signal.aborted ? "Stopped." : `${(e as Error).message}. The server may be down, or a page on another origin needs CORS (middleware.CORS).`,
      })
    } finally {
      if (abort.current === ctl) setLive(null)
    }
  }
  return { live, entry, run, stop: () => abort.current?.abort() }
}

function Stacked({ request, live, entry }: { request: React.ReactNode; live: { body: string } | null; entry?: Sent }) {
  return (
    <ResizablePanelGroup orientation="vertical" className="h-full">
      <ResizablePanel defaultSize="55%" minSize="25%">
        <div className="h-full space-y-5 overflow-auto p-3">{request}</div>
      </ResizablePanel>
      <ResizableHandle withHandle />
      <ResizablePanel defaultSize="45%" minSize="20%">
        <div className="h-full overflow-auto">
          {live ? (
            <Live body={live.body} />
          ) : entry ? (
            <Response entry={entry} />
          ) : (
            <Empty>
              <EmptyHeader>
                <EmptyMedia variant="icon">
                  <ZapIcon />
                </EmptyMedia>
                <EmptyTitle>No response yet</EmptyTitle>
                <EmptyDescription>Send the call to see the answer here.</EmptyDescription>
              </EmptyHeader>
            </Empty>
          )}
        </div>
      </ResizablePanel>
    </ResizablePanelGroup>
  )
}

const CopyRow = ({ label, value }: { label: React.ReactNode; value: string }) => (
  <Item variant="outline" size="sm">
    <ItemMedia>{label}</ItemMedia>
    <ItemContent>
      <Path path={value} />
    </ItemContent>
    <ItemActions>
      <CodeBlockCopyButton value={value} />
    </ItemActions>
  </Item>
)

function MessageFields({ name, seen = [] }: { name: string; seen?: string[] }) {
  const { protocols } = useDocs()
  const g = protocols.grpc!
  const msg = g.messages.find((m) => m.name === name)
  if (!msg) return null
  if (!msg.fields.length) return <p className="py-2 text-sm text-muted-foreground">An empty message.</p>
  return (
    <Table>
      <TableHeader>
        <TableRow>
          <TableHead>Field</TableHead>
          <TableHead>Type</TableHead>
          <TableHead>Details</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        {msg.fields.map((f) => {
          const nested = g.messages.find((m) => m.name === f.type)
          return (
            <TableRow key={f.name}>
              <TableCell className="align-top">
                <span className="flex flex-wrap items-baseline gap-1.5">
                  <code className="font-mono font-medium">{f.name}</code>
                  <span className="font-mono text-xs text-muted-foreground">= {f.number}</span>
                </span>
              </TableCell>
              <TableCell className="align-top font-mono text-xs">{f.map ? `map<string, ${f.type}>` : f.label === "repeated" ? `${f.type}[]` : f.type}</TableCell>
              <TableCell className="align-top whitespace-normal">
                <span className="flex flex-wrap items-center gap-1.5">
                  {f.label === "optional" && <Badge variant="outline">optional</Badge>}
                  {f.note && <Badge variant="outline">{f.note}</Badge>}
                </span>
                {nested && !seen.includes(nested.name) && <Nested name={nested.name} seen={[...seen, name]} />}
              </TableCell>
            </TableRow>
          )
        })}
      </TableBody>
    </Table>
  )
}

function Nested({ name, seen }: { name: string; seen: string[] }) {
  const [open, setOpen] = useState(false)
  return (
    <Collapsible open={open} onOpenChange={setOpen} className="mt-2">
      <CollapsibleTrigger className="inline-flex items-center gap-1 rounded-full border px-2.5 py-0.5 text-xs text-muted-foreground transition-colors hover:bg-muted hover:text-foreground">
        <ChevronRightIcon className={cn("size-3 transition-transform", open && "rotate-90")} />
        {open ? "Hide" : "Show"} {name}
      </CollapsibleTrigger>
      <CollapsibleContent>
        <div className="mt-2 rounded-lg border px-3">
          <MessageFields name={name} seen={seen} />
        </div>
      </CollapsibleContent>
    </Collapsible>
  )
}

export function RpcPage({ rpc }: { rpc: RPC }) {
  return <Split reference={<RpcReference rpc={rpc} />} console={<RpcConsole key={rpc.name} rpc={rpc} />} />
}

function RpcReference({ rpc }: { rpc: RPC }) {
  const { protocols, ops, spec } = useDocs()
  const g = protocols.grpc!
  const op = ops.find((o) => rpc.operation && o.operationId === rpc.operation)
  const list = g.methods
  const at = list.findIndex((m) => m.name === rpc.name)
  const prev = list[at - 1]
  const next = list[at + 1]
  const sends = rpc.kind === "client" || rpc.kind === "bidi"
  const receives = rpc.kind === "server" || rpc.kind === "bidi"
  const reqs = (rpc.security ?? []).filter((r) => Object.keys(r).length)
  return (
    <div className="space-y-6 p-6">
      <header className="space-y-3">
        <div className="flex flex-wrap items-center gap-2">
          <KindBadge kind={rpc.kind} />
          <span className="text-sm text-muted-foreground">{kindLabel[rpc.kind]} method</span>
        </div>
        <h1 className="text-2xl font-semibold tracking-tight">{rpc.summary || rpc.name}</h1>
        <CopyRow label={<Badge variant="outline">gRPC</Badge>} value={grpcPath(g, rpc)} />
      </header>

      {op ? (
        <Alert>
          <ArrowRightIcon />
          <AlertTitle>Also a REST route</AlertTitle>
          <AlertDescription>
            <a href={hrefOf(op.id)} className="underline underline-offset-4">
              {op.method.toUpperCase()} {op.path}
            </a>{" "}
            serves the same handler: a gRPC call is turned into that request, so its middleware, security and validation apply.
          </AlertDescription>
        </Alert>
      ) : (
        <Alert>
          <ArrowRightIcon />
          <AlertTitle>gRPC only</AlertTitle>
          <AlertDescription>This method has no REST route, and it is not in the OpenAPI document.</AlertDescription>
        </Alert>
      )}
      {reqs.length > 0 && (
        <Alert>
          <LockIcon />
          <AlertTitle>Authentication required</AlertTitle>
          <AlertDescription>
            {reqs.map((r) => Object.keys(r).join(" + ")).join(" or ")}, sent as call metadata (the <code>authorization</code> header). Set it in the Try it tab or under Auth at the top.
          </AlertDescription>
        </Alert>
      )}
      <Markdown text={rpc.description} />

      <section className="space-y-2">
        <h2 className="flex flex-wrap items-center gap-2 text-sm font-semibold">
          Request <code className="font-mono font-normal text-muted-foreground">{sends ? `stream ${rpc.request}` : rpc.request}</code>
        </h2>
        {sends && <p className="text-sm text-muted-foreground">The client sends any number of these messages, then closes its side.</p>}
        <MessageFields name={rpc.request} />
      </section>
      <section className="space-y-2">
        <h2 className="flex flex-wrap items-center gap-2 text-sm font-semibold">
          Response <code className="font-mono font-normal text-muted-foreground">{receives ? `stream ${rpc.response}` : rpc.response}</code>
        </h2>
        {receives && <p className="text-sm text-muted-foreground">The server sends these messages one at a time, as it has them.</p>}
        <MessageFields name={rpc.response} />
        <Code code={JSON.stringify(responseExample(g, spec, rpc, op), null, 2)} lang="json" title="Example (application/grpc+json)" />
      </section>

      <section className="space-y-2">
        <h2 className="text-sm font-semibold">Codecs</h2>
        <Table>
          <TableBody>
            {[
              ["application/grpc", "protobuf, for generated clients and grpcurl"],
              ["application/grpc+json", "the same messages as JSON, keyed by field name"],
              ["application/grpc-web, +json, -text", "for browsers, over HTTP/1.1 or HTTP/2"],
            ].map(([type, what]) => (
              <TableRow key={type}>
                <TableCell className="font-mono text-xs">{type}</TableCell>
                <TableCell className="whitespace-normal">{what}</TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </section>

      {(prev || next) && (
        <Pagination>
          <PaginationContent className="w-full justify-between">
            <PaginationItem>{prev && <PaginationPrevious href={hrefOf(grpcID(prev.name))} />}</PaginationItem>
            <PaginationItem>{next && <PaginationNext href={hrefOf(grpcID(next.name))} />}</PaginationItem>
          </PaginationContent>
        </Pagination>
      )}
    </div>
  )
}

function useRpcMessages(rpc: RPC) {
  const { protocols, spec, ops, text, setText, resetText } = useDocs()
  const g = protocols.grpc!
  const id = grpcID(rpc.name)
  const op = ops.find((o) => rpc.operation && o.operationId === rpc.operation)
  const multi = rpc.kind === "client" || rpc.kind === "bidi"
  const start = useMemo(() => requestExample(g, spec, rpc, op), [g, spec, rpc, op])
  const fallback = useMemo(() => JSON.stringify(multi ? [start, start] : start, null, 2), [multi, start])
  const body = text(id, fallback)
  const parsed = useMemo((): { messages: unknown[] } | { error: string } => {
    let v: unknown
    try {
      v = JSON.parse(body)
    } catch (e) {
      return { error: (e as Error).message }
    }
    if (!multi) return { messages: [v] }
    return Array.isArray(v) ? { messages: v } : { error: "Send a JSON list, with one entry for each message." }
  }, [body, multi])
  return { id, g, multi, body, setBody: (v: string) => setText(id, v), reset: () => resetText(id), parsed, fallback }
}

function RpcConsole({ rpc }: { rpc: RPC }) {
  const m = useRpcMessages(rpc)
  const { spec, server, grpcClient, setGrpcClient, creds } = useDocs()
  const messages = "messages" in m.parsed ? m.parsed.messages : JSON.parse(m.fallback)
  const list = Array.isArray(messages) && m.multi ? messages : [messages]
  const code = grpcSample(grpcClient, m.g, spec, rpc, server, list, creds)
  return (
    <ConsoleShell
      scope={m.id}
      tryIt={<RpcTry rpc={rpc} />}
      code={
        <div className="space-y-3">
          <ToggleGroup variant="outline" size="sm" value={[grpcClient]} onValueChange={(v) => v[0] && setGrpcClient(v[0] as typeof grpcClient)} className="flex-wrap">
            {grpcClients.map((c) => (
              <ToggleGroupItem key={c.id} value={c.id}>
                {c.label}
              </ToggleGroupItem>
            ))}
          </ToggleGroup>
          <Code code={code} lang={grpcClients.find((c) => c.id === grpcClient)!.lang} title={grpcClients.find((c) => c.id === grpcClient)!.lib} />
          <p className="text-xs text-muted-foreground">
            {grpcClient === "grpcurl"
              ? "The server answers gRPC reflection, so grpcurl needs no .proto file. Follows the Try it message and your credentials."
              : grpcClient === "go"
                ? "Generate the pb package from api.proto with protoc (see the README). Follows the Try it message and your credentials."
                : "The part of api.proto this method uses. The whole file is at /api.proto."}
          </p>
        </div>
      }
    />
  )
}

function RpcTry({ rpc }: { rpc: RPC }) {
  const { spec, server, creds } = useDocs()
  const m = useRpcMessages(rpc)
  const { live, entry, run, stop } = useCall(m.id)
  const url = server + grpcPath(m.g, rpc)
  const sample = "messages" in m.parsed ? grpcSample("grpcurl", m.g, spec, rpc, server, m.parsed.messages, creds) : ""
  const bidi = rpc.kind === "bidi"

  function send() {
    if ("error" in m.parsed) return
    const messages = m.parsed.messages
    run({ proto: "grpc", method: "grpc", path: grpcPath(m.g, rpc), url, inputs: noInputs(m.body) }, async (signal, partial) => {
      const out = await grpcWeb(url, messages, authFor(spec, rpc.security, creds, false), signal, partial)
      return {
        status: out.http,
        statusText: out.message ?? "",
        code: out.code === undefined ? String(out.http) : (grpcCodes[out.code] ?? String(out.code)),
        ok: out.code === 0,
        ms: out.ms, size: out.size, type: out.type, headers: out.headers, body: out.body,
      }
    })
  }

  return (
    <Stacked
      live={live}
      entry={entry}
      request={
        <>
          <RequestBar lead={<Badge variant="outline">gRPC</Badge>} url={url} running={!!live} send={send} stop={stop} reset={m.reset} copy={() => sample} copyLabel="Copy grpcurl" />
          <AuthFields security={rpc.security} />
          <Section title={m.multi ? "Messages" : "Message"}>
            <Textarea value={m.body} onChange={(e) => m.setBody(e.target.value)} spellCheck={false} className="min-h-40 font-mono text-xs" aria-label="Message" />
            {"error" in m.parsed ? (
              <p className="text-xs text-destructive">{m.parsed.error}</p>
            ) : (
              <p className="text-xs text-muted-foreground">
                {m.multi ? "A JSON list: one entry for each message sent. " : ""}Sent as application/grpc-web+json, so a browser can make the call.
                {bidi && " The browser sends every message first, then reads the replies."}
              </p>
            )}
          </Section>
        </>
      }
    />
  )
}

export function GrpcOverview() {
  const { protocols, server, spec } = useDocs()
  const g = protocols.grpc!
  const first = g.methods.find((m) => m.route?.startsWith("GET ") && m.kind === "unary") ?? g.methods.find((m) => m.kind === "unary") ?? g.methods[0]
  const kinds = (["unary", "server", "client", "bidi"] as Kind[]).map((k) => [k, g.methods.filter((m) => m.kind === k).length] as const).filter(([, n]) => n)
  const [proto, setProto] = useState<string | null>(null)
  const load = () => fetch("api.proto").then((r) => r.text()).then(setProto, () => setProto("// Could not load api.proto."))
  const target = new URL(server).host
  return (
    <Page>
      <header className="space-y-3">
        <div className="flex flex-wrap gap-2">
          <Badge variant="secondary">gRPC</Badge>
          {kinds.map(([k, n]) => (
            <Badge key={k} variant="outline" className="font-mono">
              {n} {k}
            </Badge>
          ))}
        </div>
        <h1 className="text-3xl font-semibold tracking-tight">gRPC</h1>
        <p className="max-w-2xl text-sm text-muted-foreground">
          The same handlers are served as gRPC methods, over HTTP/2 and gRPC-web on the port of the API. A call goes through the middleware and security of the API like a REST request does.
        </p>
        <CopyRow label={<Badge variant="outline">service</Badge>} value={g.service} />
        <ButtonGroup>
          <Button variant="outline" size="sm" nativeButton={false} render={<a href="api.proto" download />}>
            <DownloadIcon data-icon="inline-start" />
            api.proto
          </Button>
        </ButtonGroup>
      </header>

      <Card>
        <CardHeader>
          <CardTitle>Call it</CardTitle>
          <CardDescription>The server answers gRPC reflection, so grpcurl, grpcui and Postman find the methods by themselves.</CardDescription>
        </CardHeader>
        <CardContent className="space-y-3">
          <Code code={`grpcurl ${new URL(server).protocol === "https:" ? "" : "-plaintext "}${target} list`.replace("  ", " ")} lang="shell" />
          {first && <Code code={grpcSample("grpcurl", g, spec, first, server, [requestExample(g, spec, first, undefined)], {})} lang="shell" title={first.name} />}
        </CardContent>
      </Card>

      <section className="space-y-3">
        <h2 className="text-xl font-semibold tracking-tight">Methods</h2>
        <Table>
          <TableHeader>
            <TableRow>
              <TableHead>Method</TableHead>
              <TableHead>Kind</TableHead>
              <TableHead>Serves</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {g.methods.map((m) => (
              <TableRow key={m.name}>
                <TableCell>
                  <a href={hrefOf(grpcID(m.name))} className="font-mono font-medium underline-offset-4 hover:underline">
                    {m.name}
                  </a>
                </TableCell>
                <TableCell>
                  <KindBadge kind={m.kind} />
                </TableCell>
                <TableCell className="whitespace-normal text-muted-foreground">{m.route ?? m.summary ?? "gRPC only"}</TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      </section>

      <Collapsible onOpenChange={(open) => open && proto === null && load()}>
        <CollapsibleTrigger className="inline-flex items-center gap-1 rounded-full border px-3 py-1 text-sm text-muted-foreground transition-colors hover:bg-muted hover:text-foreground">
          <ChevronRightIcon className="size-3.5" />
          Show api.proto
        </CollapsibleTrigger>
        <CollapsibleContent className="mt-3">{proto !== null && <Code code={proto} lang="proto" title="api.proto" />}</CollapsibleContent>
      </Collapsible>
    </Page>
  )
}

export function ToolPage({ tool }: { tool: Tool }) {
  return <Split reference={<ToolReference tool={tool} />} console={<ToolConsole key={tool.name} tool={tool} />} />
}

function ToolReference({ tool }: { tool: Tool }) {
  const { spec, ops, protocols } = useDocs()
  const m = protocols.mcp!
  const input = toolSchema(tool.inputSchema)
  const output = toolSchema(tool.outputSchema)
  const op = ops.find((o) => `${o.method.toUpperCase()} ${o.path}` === tool.route.replace("...}", "}"))
  const reqs = (tool.security ?? []).filter((r) => Object.keys(r).length)
  const at = m.tools.findIndex((t) => t.name === tool.name)
  const prev = m.tools[at - 1]
  const next = m.tools[at + 1]
  const hasArgs = Object.keys(resolve(spec, input).properties ?? {}).length > 0
  return (
    <div className="space-y-6 p-6">
      <header className="space-y-3">
        <div className="flex flex-wrap items-center gap-2">
          <ToolBadge />
          {tool.annotations?.readOnlyHint && <Badge variant="outline">read only</Badge>}
        </div>
        <h1 className="text-2xl font-semibold tracking-tight">{tool.title || tool.name}</h1>
        <CopyRow label={<Badge variant="outline">tool</Badge>} value={tool.name} />
      </header>

      {op && (
        <Alert>
          <ArrowRightIcon />
          <AlertTitle>Backed by a REST route</AlertTitle>
          <AlertDescription>
            <a href={hrefOf(op.id)} className="underline underline-offset-4">
              {tool.route}
            </a>
            . A call runs through the API like that request, with the headers of the MCP request.
          </AlertDescription>
        </Alert>
      )}
      {reqs.length > 0 && (
        <Alert>
          <LockIcon />
          <AlertTitle>Authentication required</AlertTitle>
          <AlertDescription>
            {reqs.map((r) => Object.keys(r).join(" + ")).join(" or ")}, sent as a header of the MCP request. Set it in the Try it tab or under Auth at the top.
          </AlertDescription>
        </Alert>
      )}
      <Markdown text={tool.description} />

      <section className="space-y-2">
        <h2 className="text-sm font-semibold">Arguments</h2>
        {hasArgs ? <SchemaBody schema={input} /> : <p className="text-sm text-muted-foreground">This tool takes no arguments.</p>}
      </section>
      {output && (
        <section className="space-y-2">
          <h2 className="text-sm font-semibold">Result</h2>
          <p className="text-sm text-muted-foreground">
            The call returns <code>content</code> (the result as text) and <code>structuredContent</code> with these fields. A failed call comes back with <code>isError</code> set and the problem as text, so a model can fix its arguments.
          </p>
          <SchemaBody schema={output} />
          <Code code={JSON.stringify(example(spec, output), null, 2)} lang="json" title="structuredContent" />
        </section>
      )}

      {(prev || next) && (
        <Pagination>
          <PaginationContent className="w-full justify-between">
            <PaginationItem>{prev && <PaginationPrevious href={hrefOf(toolID(prev.name))} />}</PaginationItem>
            <PaginationItem>{next && <PaginationNext href={hrefOf(toolID(next.name))} />}</PaginationItem>
          </PaginationContent>
        </Pagination>
      )}
    </div>
  )
}

function useToolArgs(tool: Tool) {
  const { spec, text, setText, resetText } = useDocs()
  const id = toolID(tool.name)
  const fallback = useMemo(() => JSON.stringify(example(spec, toolSchema(tool.inputSchema)) ?? {}, null, 2), [spec, tool])
  const body = text(id, fallback)
  const parsed = useMemo((): { args: unknown } | { error: string } => {
    try {
      const v = JSON.parse(body)
      return v && typeof v === "object" && !Array.isArray(v) ? { args: v } : { error: "The arguments are a JSON object." }
    } catch (e) {
      return { error: (e as Error).message }
    }
  }, [body])
  return { id, body, setBody: (v: string) => setText(id, v), reset: () => resetText(id), parsed, fallback }
}

function ToolConsole({ tool }: { tool: Tool }) {
  const a = useToolArgs(tool)
  const { spec, server, mcpClient, setMcpClient, creds, protocols } = useDocs()
  const m = protocols.mcp!
  const args = "args" in a.parsed ? a.parsed.args : JSON.parse(a.fallback)
  return (
    <ConsoleShell
      scope={a.id}
      tryIt={<ToolTry tool={tool} />}
      code={
        <div className="space-y-3">
          <ToggleGroup variant="outline" size="sm" value={[mcpClient]} onValueChange={(v) => v[0] && setMcpClient(v[0] as typeof mcpClient)} className="flex-wrap">
            {mcpClients.map((c) => (
              <ToggleGroupItem key={c.id} value={c.id}>
                {c.label}
              </ToggleGroupItem>
            ))}
          </ToggleGroup>
          <Code code={mcpSample(mcpClient, spec, m, server, tool, args, creds)} lang={mcpClients.find((c) => c.id === mcpClient)!.lang} title={mcpClients.find((c) => c.id === mcpClient)!.lib} />
          <p className="text-xs text-muted-foreground">Connects any MCP client to the whole server; the call itself follows the Try it arguments and your credentials.</p>
        </div>
      }
    />
  )
}

function ToolTry({ tool }: { tool: Tool }) {
  const { spec, server, creds, protocols } = useDocs()
  const m = protocols.mcp!
  const a = useToolArgs(tool)
  const { live, entry, run, stop } = useCall(a.id)
  const url = server + m.path
  const sample = "args" in a.parsed ? mcpSample("curl", spec, m, server, tool, a.parsed.args, creds) : ""

  function send() {
    if ("error" in a.parsed) return
    const args = a.parsed.args
    run({ proto: "mcp", method: "mcp", path: `tools/call ${tool.name}`, url, inputs: noInputs(a.body) }, async (signal) => {
      const out = await mcpCall(url, tool.name, args, m.sessions, authFor(spec, tool.security, creds, false), signal)
      const v = mcpVerdict(out)
      return { status: out.http, statusText: "", code: v.code, ok: v.ok, ms: out.ms, size: out.size, type: out.type, headers: out.headers, body: out.body }
    })
  }

  return (
    <Stacked
      live={live}
      entry={entry}
      request={
        <>
          <RequestBar lead={<Badge variant="outline">MCP</Badge>} url={url} running={!!live} send={send} stop={stop} reset={a.reset} copy={() => sample} copyLabel="Copy curl" />
          <AuthFields security={tool.security} />
          <Section title="Arguments">
            <Textarea value={a.body} onChange={(e) => a.setBody(e.target.value)} spellCheck={false} className="min-h-40 font-mono text-xs" aria-label="Arguments" />
            {"error" in a.parsed ? (
              <p className="text-xs text-destructive">{a.parsed.error}</p>
            ) : (
              <p className="text-xs text-muted-foreground">
                Sent as a <code>tools/call</code> request{m.sessions ? ", after an initialize that opens a session" : ""}. The reply shows as the server sent it.
              </p>
            )}
          </Section>
        </>
      }
    />
  )
}

export function McpOverview() {
  const { protocols, server, spec, mcpClient, setMcpClient, creds } = useDocs()
  const m = protocols.mcp!
  const url = server + m.path
  const lang = mcpClients.find((c) => c.id === mcpClient)!
  return (
    <Page>
      <header className="space-y-3">
        <div className="flex flex-wrap gap-2">
          <Badge variant="secondary">MCP</Badge>
          <Badge variant="outline" className="font-mono">
            {m.tools.length} {m.tools.length === 1 ? "tool" : "tools"}
          </Badge>
          <Badge variant="outline">{m.sessions ? "sessions" : "stateless"}</Badge>
        </div>
        <h1 className="text-3xl font-semibold tracking-tight">MCP</h1>
        <p className="max-w-2xl text-sm text-muted-foreground">
          The routes marked as tools are served as a Model Context Protocol server, over its Streamable HTTP transport, so an AI assistant can call them. Only the routes you opted in are tools.
        </p>
        <CopyRow label={<Badge variant="outline">endpoint</Badge>} value={url} />
      </header>

      <Card>
        <CardHeader>
          <CardTitle>Connect a client</CardTitle>
          <CardDescription>Add the server to an assistant, or call it from code.</CardDescription>
        </CardHeader>
        <CardContent className="space-y-3">
          <ToggleGroup variant="outline" size="sm" value={[mcpClient]} onValueChange={(v) => v[0] && setMcpClient(v[0] as typeof mcpClient)} className="flex-wrap">
            {mcpClients.map((c) => (
              <ToggleGroupItem key={c.id} value={c.id}>
                {c.label}
              </ToggleGroupItem>
            ))}
          </ToggleGroup>
          <Code code={mcpSample(mcpClient, spec, m, server, undefined, undefined, creds)} lang={lang.lang} title={lang.lib} />
        </CardContent>
      </Card>

      <section className="space-y-3">
        <h2 className="text-xl font-semibold tracking-tight">Tools</h2>
        <ItemGroup className="gap-2">
          {m.tools.map((t) => (
            <Item key={t.name} variant="outline" size="sm" render={<a href={hrefOf(toolID(t.name))} />}>
              <ItemMedia>
                <ToolBadge />
              </ItemMedia>
              <ItemContent>
                <ItemTitle>
                  <code className="font-mono">{t.name}</code>
                  {t.annotations?.readOnlyHint && <Badge variant="outline">read only</Badge>}
                </ItemTitle>
                <ItemDescription>{t.title || t.description || t.route}</ItemDescription>
              </ItemContent>
              <ItemActions>
                <ArrowRightIcon className="size-4" />
              </ItemActions>
            </Item>
          ))}
        </ItemGroup>
      </section>

      <section className="space-y-3">
        <h2 className="text-xl font-semibold tracking-tight">How it behaves</h2>
        <ul className="list-disc space-y-1.5 ps-5 text-sm text-muted-foreground">
          <li>A tool call goes through the API like the REST request it stands for: middleware, security schemes and validation run, and the headers of the MCP request (such as <code>Authorization</code>) are forwarded.</li>
          <li>An error or a validation problem comes back as a result with <code>isError</code>, carrying the problem, so a model can correct its call.</li>
          <li>{m.sessions ? "Sessions are on: initialize returns an Mcp-Session-Id that later requests send, and DELETE on the endpoint ends it." : "Sessions are off, so any replica can answer; every request stands alone."}</li>
          <li>A request with an Origin from another host is refused, which stops DNS rebinding. Several messages can be sent as one batch.</li>
        </ul>
      </section>
    </Page>
  )
}
