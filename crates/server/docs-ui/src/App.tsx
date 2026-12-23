import { Fragment, useEffect, useRef, useState } from "react"
import { KeyRoundIcon, MoonIcon, SearchIcon, SunIcon } from "lucide-react"
import { cn } from "@/lib/utils"
import { type Route, hrefOf, useDocs } from "@/lib/state"
import { Breadcrumb, BreadcrumbItem, BreadcrumbLink, BreadcrumbList, BreadcrumbPage, BreadcrumbSeparator } from "@/components/ui/breadcrumb"
import { Button } from "@/components/ui/button"
import { Kbd } from "@/components/ui/kbd"
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover"
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select"
import { Separator } from "@/components/ui/separator"
import { SidebarInset, SidebarProvider, SidebarTrigger } from "@/components/ui/sidebar"
import { TooltipProvider } from "@/components/ui/tooltip"
import { AuthFields } from "@/components/auth"
import { AppSidebar } from "@/components/nav"
import { OperationPage } from "@/components/operation"
import { GrpcOverview, McpOverview, RpcPage, ToolPage } from "@/components/protocols"
import { HistoryPage, ModelPage, ModelsPage, Overview, TagPage } from "@/components/pages"
import { Search } from "@/components/search"

function crumbs(route: Route, tagOf: (id: string) => string | undefined): [string, string?][] {
  const home: [string, string] = ["Overview", hrefOf("introduction")]
  switch (route.kind) {
    case "overview":
      return [["Overview"]]
    case "tag":
      return [home, [route.tag.name]]
    case "op": {
      const tag = tagOf(route.op.id)
      return [home, ...(tag ? [[tag, hrefOf(`tag/${tag}`)] as [string, string]] : []), [route.op.summary || route.op.path]]
    }
    case "models":
      return [home, ["Models"]]
    case "model":
      return [home, ["Models", hrefOf("models")], [route.name]]
    case "history":
      return [home, ["History"]]
    case "grpc":
      return [home, ["gRPC"]]
    case "rpc":
      return [home, ["gRPC", hrefOf("grpc")], [route.rpc.summary || route.rpc.name]]
    case "mcp":
      return [home, ["MCP"]]
    case "tool":
      return [home, ["MCP", hrefOf("mcp")], [route.tool.title || route.tool.name]]
  }
}

export function App() {
  const { spec, tags, ops, route, go, servers, server, setServer, creds } = useDocs()
  const [searching, setSearching] = useState(false)
  const [dark, setDark] = useState(() => document.documentElement.classList.contains("dark"))
  const page = useRef<HTMLDivElement>(null)

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const typing = e.target instanceof HTMLElement && e.target.closest("input, textarea, [contenteditable]")
      if ((e.key === "k" && (e.metaKey || e.ctrlKey)) || (e.key === "/" && !typing)) {
        e.preventDefault()
        setSearching(true)
      } else if ((e.key === "[" || e.key === "]") && !typing && route.kind === "op") {
        const at = ops.findIndex((o) => o.id === route.op.id)
        const to = ops[at + (e.key === "]" ? 1 : -1)]
        if (to) go(to.id)
      }
    }
    window.addEventListener("keydown", onKey)
    return () => window.removeEventListener("keydown", onKey)
  }, [route, ops, go])

  useEffect(() => {
    page.current?.scrollTo(0, 0)
  }, [route])

  const tagOf = (id: string) => tags.find((t) => t.name && t.ops.some((o) => o.id === id))?.name
  const trail = crumbs(route, tagOf)
  const hasAuth = Object.keys(spec.components?.securitySchemes ?? {}).length > 0
  const signedIn = Object.values(creds).some((c) => c.token || c.user || c.pass)

  return (
    <TooltipProvider>
      <SidebarProvider>
        <AppSidebar />
        <SidebarInset className="h-svh overflow-hidden">
          <header className="flex h-12 shrink-0 items-center gap-2 border-b px-3">
            <SidebarTrigger />
            <Separator orientation="vertical" className="h-4" />
            <Breadcrumb className="min-w-0 flex-1">
              <BreadcrumbList className="flex-nowrap">
                {trail.map(([label, href], i) => (
                  <Fragment key={label + i}>
                    {i > 0 && <BreadcrumbSeparator className="hidden sm:block" />}
                    <BreadcrumbItem className={cn("min-w-0", href && "hidden sm:inline-flex")}>
                      {href ? <BreadcrumbLink href={href} className="capitalize">{label}</BreadcrumbLink> : <BreadcrumbPage className="truncate capitalize">{label}</BreadcrumbPage>}
                    </BreadcrumbItem>
                  </Fragment>
                ))}
              </BreadcrumbList>
            </Breadcrumb>
            <Select value={server} onValueChange={(v) => setServer(v as string)}>
              <SelectTrigger size="sm" className="w-28 font-mono text-xs sm:w-40 lg:w-52" aria-label="Server">
                <SelectValue />
              </SelectTrigger>
              <SelectContent align="end">
                {servers.map((s) => (
                  <SelectItem key={s.url} value={s.url} className="font-mono text-xs">
                    {s.url}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            {hasAuth && (
              <Popover>
                <PopoverTrigger render={<Button variant={signedIn ? "secondary" : "outline"} size="sm" aria-label="Auth" />}>
                  <KeyRoundIcon data-icon="inline-start" />
                  <span className="hidden sm:inline">Auth</span>
                </PopoverTrigger>
                <PopoverContent align="end" className="w-80">
                  <AuthFields />
                </PopoverContent>
              </Popover>
            )}
            <Button variant="outline" size="sm" onClick={() => setSearching(true)} aria-label="Search">
              <SearchIcon data-icon="inline-start" />
              <span className="hidden sm:inline">Search</span>
              <Kbd className="hidden sm:inline-flex">{navigator.platform.startsWith("Mac") ? "⌘" : "Ctrl"} K</Kbd>
            </Button>
            <Button
              variant="ghost"
              size="icon-sm"
              aria-label={dark ? "Light mode" : "Dark mode"}
              onClick={() => {
                document.documentElement.classList.toggle("dark", !dark)
                try {
                  localStorage.setItem("minato-docs-theme", dark ? "light" : "dark")
                } catch {
                }
                setDark(!dark)
              }}
            >
              {dark ? <SunIcon /> : <MoonIcon />}
            </Button>
          </header>
          {route.kind === "op" || route.kind === "rpc" || route.kind === "tool" ? (
            <div className="min-h-0 flex-1">
              {route.kind === "op" && <OperationPage key={route.op.id} op={route.op} />}
              {route.kind === "rpc" && <RpcPage key={route.rpc.name} rpc={route.rpc} />}
              {route.kind === "tool" && <ToolPage key={route.tool.name} tool={route.tool} />}
            </div>
          ) : (
            <div ref={page} className="min-h-0 flex-1 overflow-auto">
              {route.kind === "overview" && <Overview />}
              {route.kind === "tag" && <TagPage name={route.tag.name} />}
              {route.kind === "models" && <ModelsPage />}
              {route.kind === "model" && <ModelPage name={route.name} />}
              {route.kind === "history" && <HistoryPage />}
              {route.kind === "grpc" && <GrpcOverview />}
              {route.kind === "mcp" && <McpOverview />}
            </div>
          )}
        </SidebarInset>
        <Search open={searching} onOpenChange={setSearching} />
      </SidebarProvider>
    </TooltipProvider>
  )
}
