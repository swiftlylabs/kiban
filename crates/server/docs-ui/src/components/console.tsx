import { createContext, use, useEffect, useRef, useState } from "react"
import { ChevronRightIcon, CopyIcon, CheckIcon, PanelRightCloseIcon, RotateCcwIcon, SendIcon, SquareIcon, Trash2Icon, HistoryIcon, ZapIcon } from "lucide-react"
import { type Op, constraints, resolve, typeLabel } from "@/lib/openapi"
import { type Inputs, binaryField, buildRequest, clients, formMedia, snippet } from "@/lib/request"
import { type Sent, useDocs } from "@/lib/state"
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert"
import { Button } from "@/components/ui/button"
import { Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from "@/components/ui/empty"
import { Input } from "@/components/ui/input"
import { InputGroup, InputGroupAddon, InputGroupInput } from "@/components/ui/input-group"
import { Item, ItemActions, ItemContent, ItemDescription, ItemGroup, ItemMedia, ItemTitle } from "@/components/ui/item"
import { Label } from "@/components/ui/label"
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "@/components/ui/resizable"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Spinner } from "@/components/ui/spinner"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { Textarea } from "@/components/ui/textarea"
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group"
import { Code, Method, Path, Status } from "@/components/bits"
import { AuthFields } from "@/components/auth"
import { exampleInputs } from "@/lib/request"

const maxShown = 1 << 20

export const isText = (type: string) => /json|text\/|xml|javascript|event-stream|x-www-form-urlencoded/.test(type)

export const sizeText = (n: number) => (n < 1024 ? `${n} B` : `${(n / 1024).toFixed(1)} KB`)

export function Field({ name, required, hint, children }: { name: string; required?: boolean; hint?: string; children: React.ReactNode }) {
  return (
    <Label className="grid gap-1.5">
      <span className="flex items-baseline gap-2 text-xs">
        <span className="font-mono font-medium">{name}</span>
        {required && <span className="text-destructive">required</span>}
        {hint && <span className="truncate font-mono font-normal text-muted-foreground">{hint}</span>}
      </span>
      {children}
    </Label>
  )
}

export function Console({ op }: { op: Op }) {
  return <ConsoleShell scope={op.id} tryIt={<TryIt op={op} />} code={<CodeTab op={op} />} />
}

// Set by the side-by-side layout so the console can offer to hide itself; null where it cannot (mobile tabs).
export const ConsoleControl = createContext<(() => void) | null>(null)

// Always visible above the form: the URL, Send, and Ctrl/Cmd+Enter from any field.
export function RequestBar({ lead, url, running, send, stop, reset, copy, copyLabel }: {
  lead: React.ReactNode
  url: string
  running: boolean
  send: () => void
  stop: () => void
  reset: () => void
  copy: () => string
  copyLabel: string
}) {
  const [copied, setCopied] = useState(false)
  const bar = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!copied) return
    const t = setTimeout(() => setCopied(false), 1500)
    return () => clearTimeout(t)
  }, [copied])
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // offsetParent is null while the Try it tab is hidden, so Send never fires from the Code tab.
      if (e.key !== "Enter" || !(e.metaKey || e.ctrlKey) || !bar.current?.offsetParent) return
      e.preventDefault()
      if (!running) send()
    }
    window.addEventListener("keydown", onKey)
    return () => window.removeEventListener("keydown", onKey)
  }, [running, send])
  return (
    <div ref={bar} className="sticky top-0 z-10 -mx-3 -mt-3 flex items-center gap-2 border-b bg-background px-3 py-2">
      <InputGroup className="min-w-0 flex-1">
        <InputGroupAddon>{lead}</InputGroupAddon>
        <InputGroupInput readOnly value={url} title={url} className="font-mono text-xs" />
      </InputGroup>
      {running ? (
        <Button size="sm" variant="outline" onClick={stop}>
          <SquareIcon data-icon="inline-start" />
          Stop
        </Button>
      ) : (
        <Button size="sm" onClick={send} title="Send (Ctrl+Enter)">
          <SendIcon data-icon="inline-start" />
          Send
        </Button>
      )}
      <Button size="icon-sm" variant="ghost" onClick={reset} aria-label="Reset" title="Reset to the example">
        <RotateCcwIcon />
      </Button>
      <Button
        size="icon-sm"
        variant="ghost"
        aria-label={copyLabel}
        title={copyLabel}
        onClick={() => navigator.clipboard.writeText(copy()).then(() => setCopied(true)).catch(() => {})}
      >
        {copied ? <CheckIcon /> : <CopyIcon />}
      </Button>
    </div>
  )
}

export function ConsoleShell({ scope, tryIt, code }: { scope: string; tryIt: React.ReactNode; code: React.ReactNode }) {
  const { history } = useDocs()
  const hide = use(ConsoleControl)
  const [tab, setTab] = useState("try")
  return (
    <Tabs value={tab} onValueChange={(v) => setTab(v as string)} className="h-full gap-0">
      <div className="flex items-center justify-between gap-2 border-b px-3 py-2">
        <TabsList variant="line">
          <TabsTrigger value="try">Try it</TabsTrigger>
          <TabsTrigger value="code">Code</TabsTrigger>
          <TabsTrigger value="history">History{history.length > 0 && ` (${history.length})`}</TabsTrigger>
        </TabsList>
        {hide && (
          <Button variant="ghost" size="icon-sm" onClick={hide} aria-label="Hide this panel" title="Hide this panel">
            <PanelRightCloseIcon />
          </Button>
        )}
      </div>
      <TabsContent value="try" keepMounted className="relative min-h-0 flex-1">
        <div className="absolute inset-0">{tryIt}</div>
      </TabsContent>
      <TabsContent value="code" className="min-h-0 flex-1 overflow-auto p-3">
        {code}
      </TabsContent>
      <TabsContent value="history" className="min-h-0 flex-1 overflow-auto p-3">
        <HistoryList scope={scope} onPick={() => setTab("try")} />
      </TabsContent>
    </Tabs>
  )
}

function TryIt({ op }: { op: Op }) {
  const { spec, server, creds, draft, setDraft, resetDraft, history, record, focus } = useDocs()
  const inputs = draft(op)
  const [live, setLive] = useState<{ body: string } | null>(null)
  const abort = useRef<AbortController | null>(null)
  useEffect(() => () => abort.current?.abort(), [])

  const req = buildRequest(spec, op, server, inputs, creds, false)
  const set = (where: "path" | "query" | "header", name: string, v: string) =>
    setDraft(op, { ...inputs, [where]: { ...inputs[where], [name]: v } })
  const media = Object.keys(op.requestBody?.content ?? {}).filter((m) => !m.includes("protobuf"))
  const entry = history.find((h) => h.n === focus && h.opId === op.id) ?? history.find((h) => h.opId === op.id)

  async function send() {
    abort.current?.abort()
    const ctl = new AbortController()
    abort.current = ctl
    const started = performance.now()
    const base = { opId: op.id, method: op.method, path: op.path, url: req.url, at: Date.now(), inputs }
    setLive({ body: "" })
    let body: BodyInit | undefined = req.body
    if (req.form) {
      if (req.media === "multipart/form-data") {
        const fd = new FormData()
        for (const f of req.form) fd.append(f.name, f.file ?? f.value)
        body = fd
      } else body = new URLSearchParams(req.form.map((f) => [f.name, f.value]))
    }
    try {
      const res = await fetch(req.url, { method: req.method, headers: req.headers, body, signal: ctl.signal })
      const type = res.headers.get("Content-Type") ?? ""
      let text = ""
      let size = 0
      if (res.body && isText(type)) {
        const reader = res.body.pipeThrough(new TextDecoderStream()).getReader()
        for (;;) {
          const { done, value } = await reader.read()
          if (done) break
          size += value.length
          if (text.length < maxShown) text += value
          setLive({ body: text })
        }
      } else {
        size = (await res.arrayBuffer()).byteLength
      }
      if (type.includes("json")) {
        try {
          text = JSON.stringify(JSON.parse(text), null, 2)
        } catch {
        }
      }
      record({ ...base, status: res.status, statusText: res.statusText, ms: Math.round(performance.now() - started), size, type, headers: [...res.headers.entries()], body: text })
    } catch (e) {
      record({
        ...base, status: 0, statusText: "", ms: Math.round(performance.now() - started), size: 0, type: "", headers: [], body: "",
        error: ctl.signal.aborted ? "Stopped." : `${(e as Error).message}. The server may be down, or a page on another origin needs CORS (middleware.CORS).`,
      })
    } finally {
      if (abort.current === ctl) setLive(null)
    }
  }

  return (
    <ResizablePanelGroup orientation="vertical" className="h-full">
      <ResizablePanel defaultSize="55%" minSize="25%">
        <div className="h-full space-y-5 overflow-auto p-3">
          <RequestBar
            lead={<Method method={op.method} />}
            url={req.url}
            running={!!live}
            send={send}
            stop={() => abort.current?.abort()}
            reset={() => resetDraft(op)}
            copy={() => snippet("shell", buildRequest(spec, op, server, inputs, creds, true))}
            copyLabel="Copy cURL"
          />

          <AuthFields op={op} />
          {(["path", "query", "header"] as const).map((where) => {
            const params = op.parameters?.filter((p) => p.in === where) ?? []
            if (!params.length) return null
            return (
              <Section key={where} title={{ path: "Path", query: "Query", header: "Headers" }[where]}>
                {params.map((p) => (
                  <Field key={p.name} name={p.name} required={p.required} hint={[typeLabel(spec, p.schema), ...constraints(resolve(spec, p.schema))].join(" · ")}>
                    <Input value={inputs[where][p.name] ?? ""} onChange={(e) => set(where, p.name, e.target.value)} className="h-8 font-mono text-xs" />
                  </Field>
                ))}
              </Section>
            )
          })}
          {op.parameters?.some((p) => p.in === "cookie") && (
            <p className="text-xs text-muted-foreground">Browsers do not let a page set cookies on a request; cookie parameters are sent only if the browser already has them.</p>
          )}
          {op.requestBody && (
            <Section
              title="Body"
              aside={
                media.length > 1 && (
                  <Select value={inputs.media} onValueChange={(m) => setDraft(op, { ...exampleInputs(spec, op, m as string), path: inputs.path, query: inputs.query, header: inputs.header })}>
                    <SelectTrigger size="sm" className="h-7 font-mono text-xs">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent align="end">
                      {media.map((m) => (
                        <SelectItem key={m} value={m} className="font-mono text-xs">
                          {m}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                )
              }
            >
              {formMedia(inputs.media) ? (
                <FormFields op={op} inputs={inputs} setInputs={(i) => setDraft(op, i)} />
              ) : inputs.media && media.includes(inputs.media) ? (
                <Textarea value={inputs.body} onChange={(e) => setDraft(op, { ...inputs, body: e.target.value })} spellCheck={false} className="min-h-40 font-mono text-xs" />
              ) : (
                <p className="text-xs text-muted-foreground">This body is protobuf, which a browser form cannot write. Use JSON, or one of the code samples.</p>
              )}
            </Section>
          )}
        </div>
      </ResizablePanel>
      <ResizableHandle withHandle />
      <ResizablePanel defaultSize="45%" minSize="20%">
        <div className="h-full overflow-auto">
          {live ? <Live body={live.body} /> : entry ? <Response entry={entry} /> : (
            <Empty>
              <EmptyHeader>
                <EmptyMedia variant="icon">
                  <ZapIcon />
                </EmptyMedia>
                <EmptyTitle>No response yet</EmptyTitle>
                <EmptyDescription>Send the request to see the answer here.</EmptyDescription>
              </EmptyHeader>
            </Empty>
          )}
        </div>
      </ResizablePanel>
    </ResizablePanelGroup>
  )
}

export function Section({ title, aside, children }: { title: string; aside?: React.ReactNode; children: React.ReactNode }) {
  return (
    <div>
      <div className="mb-2 flex items-center justify-between gap-2">
        <h4 className="text-xs font-semibold tracking-wide text-muted-foreground uppercase">{title}</h4>
        {aside}
      </div>
      <div className="space-y-2.5">{children}</div>
    </div>
  )
}

function FormFields({ op, inputs, setInputs }: { op: Op; inputs: Inputs; setInputs: (i: Inputs) => void }) {
  const { spec } = useDocs()
  const schema = resolve(spec, op.requestBody!.content[inputs.media!]?.schema)
  return (
    <>
      {Object.entries(schema.properties ?? {}).map(([name, s]) => (
        <Field key={name} name={name} required={schema.required?.includes(name)} hint={typeLabel(spec, s)}>
          {binaryField(spec, s) ? (
            <Input type="file" className="h-8 text-xs" onChange={(e) => setInputs({ ...inputs, form: { ...inputs.form, [name]: e.target.files?.[0] ?? "" } })} />
          ) : (
            <Input value={String(inputs.form[name] ?? "")} onChange={(e) => setInputs({ ...inputs, form: { ...inputs.form, [name]: e.target.value } })} className="h-8 font-mono text-xs" />
          )}
        </Field>
      ))}
    </>
  )
}

export function Live({ body }: { body: string }) {
  return body ? (
    <div className="p-3">
      <Code code={body} lang="json" />
    </div>
  ) : (
    <div className="grid h-full place-items-center">
      <Spinner />
    </div>
  )
}

export function Response({ entry }: { entry: Sent }) {
  if (entry.error)
    return (
      <div className="p-3">
        <Alert variant="destructive">
          <AlertTitle>Request failed</AlertTitle>
          <AlertDescription>{entry.error}</AlertDescription>
        </Alert>
      </div>
    )
  return (
    <Tabs defaultValue="body" className="h-full gap-0">
      <div className="flex items-center gap-3 border-b px-3 py-1.5 text-xs">
        <Status code={entry.code ?? entry.status} ok={entry.ok} />
        <span className="text-muted-foreground">{entry.statusText}</span>
        <span className="text-muted-foreground">{entry.ms} ms</span>
        <span className="text-muted-foreground">{sizeText(entry.size)}</span>
        <TabsList variant="line" className="ms-auto">
          <TabsTrigger value="body">Body</TabsTrigger>
          <TabsTrigger value="headers">Headers</TabsTrigger>
        </TabsList>
      </div>
      <TabsContent value="body" className="min-h-0 flex-1 overflow-auto p-3">
        {isText(entry.type) ? (
          entry.body ? <Code code={entry.body} lang="json" /> : <p className="text-sm text-muted-foreground">No body</p>
        ) : (
          <p className="text-sm text-muted-foreground">
            {sizeText(entry.size)} of {entry.type || "binary data"}.
          </p>
        )}
      </TabsContent>
      <TabsContent value="headers" className="min-h-0 flex-1 overflow-auto p-3">
        <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1.5 font-mono text-xs">
          {entry.headers.map(([k, v]) => (
            <div key={k} className="contents">
              <dt className="text-muted-foreground">{k}</dt>
              <dd className="break-all">{v}</dd>
            </div>
          ))}
        </dl>
      </TabsContent>
    </Tabs>
  )
}

function CodeTab({ op }: { op: Op }) {
  const { spec, server, client, setClient, creds, draft } = useDocs()
  const code = snippet(client, buildRequest(spec, op, server, draft(op), creds, true))
  return (
    <div className="space-y-3">
      <ToggleGroup variant="outline" size="sm" value={[client]} onValueChange={(v) => v[0] && setClient(v[0] as typeof client)} className="flex-wrap">
        {clients.map((c) => (
          <ToggleGroupItem key={c.id} value={c.id} aria-label={c.label}>
            {c.label}
          </ToggleGroupItem>
        ))}
      </ToggleGroup>
      <Code code={code} lang={clients.find((c) => c.id === client)!.lang} title={clients.find((c) => c.id === client)!.lib} />
      <p className="text-xs text-muted-foreground">Follows the Try it fields, the server and your credentials.</p>
    </div>
  )
}

export function HistoryList({ scope: only, onPick }: { scope?: string; onPick?: () => void }) {
  const { history, show, clearHistory } = useDocs()
  const [scope, setScope] = useState<"op" | "all">(only ? "op" : "all")
  const entries = scope === "op" && only ? history.filter((h) => h.opId === only) : history
  return (
    <div className="space-y-3">
      <div className="flex items-center justify-between gap-2">
        {only ? (
          <ToggleGroup variant="outline" size="sm" value={[scope]} onValueChange={(v) => v[0] && setScope(v[0] as "op" | "all")}>
            <ToggleGroupItem value="op">This operation</ToggleGroupItem>
            <ToggleGroupItem value="all">All</ToggleGroupItem>
          </ToggleGroup>
        ) : (
          <span />
        )}
        {history.length > 0 && (
          <Button size="sm" variant="ghost" onClick={clearHistory}>
            <Trash2Icon data-icon="inline-start" />
            Clear
          </Button>
        )}
      </div>
      {entries.length === 0 ? (
        <Empty>
          <EmptyHeader>
            <EmptyMedia variant="icon">
              <HistoryIcon />
            </EmptyMedia>
            <EmptyTitle>Nothing sent yet</EmptyTitle>
            <EmptyDescription>Requests you send from this page show up here, until you close the tab.</EmptyDescription>
          </EmptyHeader>
        </Empty>
      ) : (
        <ItemGroup className="gap-2">
          {entries.map((e) => (
            <Item
              key={e.n}
              variant="outline"
              size="sm"
              render={
                <button
                  type="button"
                  onClick={() => {
                    show(e)
                    onPick?.()
                  }}
                  className="w-full text-left"
                />
              }
            >
              <ItemMedia>
                <Status code={e.code ?? e.status} ok={e.ok} />
              </ItemMedia>
              <ItemContent>
                <ItemTitle>
                  <Method method={e.method} />
                  <Path path={e.path} className="text-xs" />
                </ItemTitle>
                <ItemDescription>
                  {e.error ? e.error : `${e.ms} ms · ${sizeText(e.size)} · ${new Date(e.at).toLocaleTimeString()}`}
                </ItemDescription>
              </ItemContent>
              <ItemActions>
                <ChevronRightIcon className="size-4" />
              </ItemActions>
            </Item>
          ))}
        </ItemGroup>
      )}
    </div>
  )
}
