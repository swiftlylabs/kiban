import { ArrowRightIcon, DownloadIcon } from "lucide-react"
import { type Op, children, example, refName, single, typeLabel } from "@/lib/openapi"
import { buildRequest, clients, exampleInputs, snippet } from "@/lib/request"
import { grpcID, toolID } from "@/lib/protocols"
import { hrefOf, kindOf, useDocs, usedBy } from "@/lib/state"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { ButtonGroup } from "@/components/ui/button-group"
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card"
import { Item, ItemActions, ItemContent, ItemDescription, ItemGroup, ItemMedia, ItemTitle } from "@/components/ui/item"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table"
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group"
import { AuthFields } from "@/components/auth"
import { Code, KindBadge, Markdown, Method, Path, ToolBadge } from "@/components/bits"
import { HistoryList } from "@/components/console"
import { Properties, Property } from "@/components/schema"

export function OpItem({ op }: { op: Op }) {
  return (
    <Item variant="outline" size="sm" render={<a href={hrefOf(op.id)} />}>
      <ItemMedia>
        <Method method={op.method} />
      </ItemMedia>
      <ItemContent>
        <ItemTitle>{op.summary || op.path}</ItemTitle>
        <ItemDescription>
          <Path path={op.path} className="text-xs" />
        </ItemDescription>
      </ItemContent>
      <ItemActions>
        <ArrowRightIcon className="size-4" />
      </ItemActions>
    </Item>
  )
}

export const Page = ({ children }: { children: React.ReactNode }) => <div className="mx-auto max-w-5xl space-y-8 p-6 lg:p-10">{children}</div>

export function Overview() {
  const { spec, protocols, tags, ops, servers, server, setServer, client, setClient, creds } = useDocs()
  const schemes = Object.keys(spec.components?.securitySchemes ?? {})
  const models = Object.keys(spec.components?.schemas ?? {})
  const start = ops.find((o) => o.method === "get" && !o.parameters?.some((p) => p.required) && !o.security?.length) ?? ops[0]
  const lang = clients.find((c) => c.id === client)!
  return (
    <Page>
      <header className="space-y-4">
        <div className="flex flex-wrap gap-2">
          <Badge variant="secondary" className="font-mono">
            v{spec.info.version}
          </Badge>
          <Badge variant="outline" className="font-mono">
            OAS {spec.openapi}
          </Badge>
        </div>
        <h1 className="text-4xl font-semibold tracking-tight">{spec.info.title}</h1>
        <Markdown text={spec.info.description} className="max-w-2xl text-base" />
        <ButtonGroup>
          <Button variant="outline" size="sm" nativeButton={false} render={<a href="openapi.json" download />}>
            <DownloadIcon data-icon="inline-start" />
            openapi.json
          </Button>
          <Button variant="outline" size="sm" nativeButton={false} render={<a href="openapi.yaml" download />}>
            <DownloadIcon data-icon="inline-start" />
            openapi.yaml
          </Button>
        </ButtonGroup>
      </header>

      <div className="grid grid-cols-[repeat(auto-fit,minmax(9rem,1fr))] gap-4">
        {[
          ["Operations", ops.length],
          ...(protocols.grpc ? [["gRPC methods", protocols.grpc.methods.length]] : []),
          ...(protocols.mcp ? [["MCP tools", protocols.mcp.tools.length]] : []),
          ["Models", models.length],
          ["Auth schemes", schemes.length],
        ].map(([label, value]) => (
          <Card key={label} size="sm">
            <CardHeader>
              <CardDescription>{label}</CardDescription>
              <CardTitle className="font-mono text-3xl">{value}</CardTitle>
            </CardHeader>
          </Card>
        ))}
      </div>

      <div className="grid gap-4 lg:grid-cols-2">
        <Card>
          <CardHeader>
            <CardTitle>Get started</CardTitle>
            <CardDescription>Choose where requests go and how to call them. Every sample and test request follows this.</CardDescription>
          </CardHeader>
          <CardContent className="space-y-5">
            <div className="space-y-2">
              <h4 className="text-xs font-semibold tracking-wide text-muted-foreground uppercase">Server</h4>
              <Select value={server} onValueChange={(v) => setServer(v as string)}>
                <SelectTrigger className="w-full font-mono text-xs">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {servers.map((s) => (
                    <SelectItem key={s.url} value={s.url} className="font-mono text-xs">
                      {s.url}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
            <AuthFields />
            <div className="space-y-2">
              <h4 className="text-xs font-semibold tracking-wide text-muted-foreground uppercase">Language</h4>
              <ToggleGroup variant="outline" size="sm" value={[client]} onValueChange={(v) => v[0] && setClient(v[0] as typeof client)} className="flex-wrap">
                {clients.map((c) => (
                  <ToggleGroupItem key={c.id} value={c.id}>
                    {c.label}
                  </ToggleGroupItem>
                ))}
              </ToggleGroup>
            </div>
          </CardContent>
        </Card>

        {start && (
          <Card>
            <CardHeader>
              <CardTitle>First request</CardTitle>
              <CardDescription>
                {start.summary || start.path}, in {lang.label}.
              </CardDescription>
            </CardHeader>
            <CardContent className="space-y-3">
              <Code code={snippet(client, buildRequest(spec, start, server, exampleInputs(spec, start), creds, true))} lang={lang.lang} title={lang.lib} />
              <Button size="sm" variant="outline" nativeButton={false} render={<a href={hrefOf(start.id)} />}>
                Open and try it
                <ArrowRightIcon data-icon="inline-end" />
              </Button>
            </CardContent>
          </Card>
        )}
      </div>

      <section className="space-y-4">
        <h2 className="text-xl font-semibold tracking-tight">Browse</h2>
        <div className="grid gap-4 md:grid-cols-2">
          {protocols.grpc && (
            <Card>
              <CardHeader>
                <CardTitle>gRPC</CardTitle>
                <CardDescription>
                  {protocols.grpc.methods.length} {protocols.grpc.methods.length === 1 ? "method" : "methods"} · {protocols.grpc.service}
                </CardDescription>
              </CardHeader>
              <CardContent>
                <ItemGroup className="gap-2">
                  {protocols.grpc.methods.slice(0, 4).map((m) => (
                    <Item key={m.name} variant="outline" size="sm" render={<a href={hrefOf(grpcID(m.name))} />}>
                      <ItemMedia>
                        <KindBadge kind={m.kind} />
                      </ItemMedia>
                      <ItemContent>
                        <ItemTitle>{m.summary || m.name}</ItemTitle>
                        <ItemDescription className="font-mono text-xs">{m.name}</ItemDescription>
                      </ItemContent>
                    </Item>
                  ))}
                </ItemGroup>
                <Button variant="link" size="sm" className="mt-2" nativeButton={false} render={<a href={hrefOf("grpc")} />}>
                  About gRPC
                  <ArrowRightIcon data-icon="inline-end" />
                </Button>
              </CardContent>
            </Card>
          )}
          {protocols.mcp && (
            <Card>
              <CardHeader>
                <CardTitle>MCP</CardTitle>
                <CardDescription>
                  {protocols.mcp.tools.length} {protocols.mcp.tools.length === 1 ? "tool" : "tools"} · {protocols.mcp.path}
                </CardDescription>
              </CardHeader>
              <CardContent>
                <ItemGroup className="gap-2">
                  {protocols.mcp.tools.slice(0, 4).map((t) => (
                    <Item key={t.name} variant="outline" size="sm" render={<a href={hrefOf(toolID(t.name))} />}>
                      <ItemMedia>
                        <ToolBadge />
                      </ItemMedia>
                      <ItemContent>
                        <ItemTitle>{t.title || t.name}</ItemTitle>
                        <ItemDescription className="font-mono text-xs">{t.name}</ItemDescription>
                      </ItemContent>
                    </Item>
                  ))}
                </ItemGroup>
                <Button variant="link" size="sm" className="mt-2" nativeButton={false} render={<a href={hrefOf("mcp")} />}>
                  Connect a client
                  <ArrowRightIcon data-icon="inline-end" />
                </Button>
              </CardContent>
            </Card>
          )}
          {tags.map((tag) => (
            <Card key={tag.name}>
              <CardHeader>
                <CardTitle className="capitalize">{tag.name || "Operations"}</CardTitle>
                <CardDescription>
                  {tag.ops.length} {tag.ops.length === 1 ? "operation" : "operations"}
                  {tag.description && ` · ${tag.description}`}
                </CardDescription>
              </CardHeader>
              <CardContent>
                <ItemGroup className="gap-2">
                  {tag.ops.slice(0, 4).map((op) => (
                    <OpItem key={op.id} op={op} />
                  ))}
                </ItemGroup>
                {tag.name && tag.ops.length > 4 && (
                  <Button variant="link" size="sm" className="mt-2" nativeButton={false} render={<a href={hrefOf(`tag/${tag.name}`)} />}>
                    All {tag.ops.length}
                    <ArrowRightIcon data-icon="inline-end" />
                  </Button>
                )}
              </CardContent>
            </Card>
          ))}
        </div>
      </section>
    </Page>
  )
}

export function TagPage({ name }: { name: string }) {
  const { tags } = useDocs()
  const tag = tags.find((t) => t.name === name)!
  return (
    <Page>
      <header className="space-y-2">
        <h1 className="text-3xl font-semibold tracking-tight capitalize">{tag.name}</h1>
        <Markdown text={tag.description} />
      </header>
      <ItemGroup className="gap-2">
        {tag.ops.map((op) => (
          <OpItem key={op.id} op={op} />
        ))}
      </ItemGroup>
    </Page>
  )
}

export function ModelsPage() {
  const { spec, ops } = useDocs()
  const names = Object.keys(spec.components?.schemas ?? {}).sort()
  return (
    <Page>
      <header className="space-y-2">
        <h1 className="text-3xl font-semibold tracking-tight">Models</h1>
        <p className="text-sm text-muted-foreground">The types the operations send and return.</p>
      </header>
      <Table>
        <TableHeader>
          <TableRow>
            <TableHead>Name</TableHead>
            <TableHead>Kind</TableHead>
            <TableHead className="text-end">Fields</TableHead>
            <TableHead className="text-end">Used by</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {names.map((name) => {
            const s = spec.components!.schemas![name]
            return (
              <TableRow key={name}>
                <TableCell>
                  <a href={hrefOf(`model/${name}`)} className="font-mono font-medium underline-offset-4 hover:underline">
                    {name}
                  </a>
                </TableCell>
                <TableCell>
                  <Badge variant="outline">{kindOf(spec, name)}</Badge>
                </TableCell>
                <TableCell className="text-end font-mono">{Object.keys(s.properties ?? {}).length || ""}</TableCell>
                <TableCell className="text-end font-mono">{usedBy(ops, name).length}</TableCell>
              </TableRow>
            )
          })}
        </TableBody>
      </Table>
    </Page>
  )
}

export function ModelPage({ name }: { name: string }) {
  const { spec, ops } = useDocs()
  const s = spec.components?.schemas?.[name]
  if (!s)
    return (
      <Page>
        <h1 className="text-3xl font-semibold tracking-tight">No model called {name}</h1>
      </Page>
    )
  const obj = children(spec, s)
  const users = usedBy(ops, name)
  const sample = JSON.stringify(example(spec, { $ref: `#/components/schemas/${name}` }), null, 2)
  return (
    <Page>
      <header className="space-y-3">
        <div className="flex flex-wrap items-center gap-2">
          <Badge variant="outline">{kindOf(spec, name)}</Badge>
          {refName(s) === undefined && single(spec, s).type === "array" && <Badge variant="secondary">{typeLabel(spec, s)}</Badge>}
        </div>
        <h1 className="font-mono text-3xl font-semibold tracking-tight">{name}</h1>
        <Markdown text={s.description} />
      </header>
      <section className="space-y-2">
        <h2 className="text-sm font-semibold">Fields</h2>
        {obj ? <Properties schema={obj} seen={[name]} /> : <Property name={name} schema={s} />}
      </section>
      <section className="space-y-2">
        <h2 className="text-sm font-semibold">Example</h2>
        <Code code={sample} lang="json" />
      </section>
      <section className="space-y-2">
        <h2 className="text-sm font-semibold">Used by</h2>
        {users.length ? (
          <ItemGroup className="gap-2">
            {users.map((op) => (
              <OpItem key={op.id} op={op} />
            ))}
          </ItemGroup>
        ) : (
          <p className="text-sm text-muted-foreground">No operation uses this model directly.</p>
        )}
      </section>
    </Page>
  )
}

export function HistoryPage() {
  return (
    <Page>
      <header className="space-y-2">
        <h1 className="text-3xl font-semibold tracking-tight">History</h1>
        <p className="text-sm text-muted-foreground">Requests sent from this page. Open one to see its response and send it again.</p>
      </header>
      <HistoryList />
    </Page>
  )
}
