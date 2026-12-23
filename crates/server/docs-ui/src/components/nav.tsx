import { useEffect, useState } from "react"
import { AnchorIcon, BoxesIcon, ChevronRightIcon, HistoryIcon, HomeIcon } from "lucide-react"
import { cn } from "@/lib/utils"
import { grpcID, toolID } from "@/lib/protocols"
import { hrefOf, useDocs } from "@/lib/state"
import {
  Sidebar,
  SidebarContent,
  SidebarFooter,
  SidebarGroup,
  SidebarGroupAction,
  SidebarGroupContent,
  SidebarGroupLabel,
  SidebarHeader,
  SidebarInput,
  SidebarMenu,
  SidebarMenuBadge,
  SidebarMenuButton,
  SidebarMenuItem,
  SidebarRail,
} from "@/components/ui/sidebar"
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group"
import { KindBadge, Method, ToolBadge } from "@/components/bits"

function NavGroup({ name, href, count, open, onToggle, className, children }: {
  name: string
  href?: string
  count: number
  open: boolean
  onToggle: () => void
  className?: string
  children: React.ReactNode
}) {
  return (
    <SidebarGroup>
      <SidebarGroupLabel render={href ? <a href={href} /> : undefined} className={className}>
        {name}
        <span className="ms-1.5 font-mono text-[0.65rem] font-normal opacity-60">{count}</span>
      </SidebarGroupLabel>
      <SidebarGroupAction onClick={onToggle} aria-expanded={open} aria-label={`${open ? "Collapse" : "Expand"} ${name}`}>
        <ChevronRightIcon className={cn("transition-transform", open && "rotate-90")} />
      </SidebarGroupAction>
      {open && (
        <SidebarGroupContent>
          <SidebarMenu>{children}</SidebarMenu>
        </SidebarGroupContent>
      )}
    </SidebarGroup>
  )
}

export function AppSidebar() {
  const { spec, protocols, tags, ops, route, go, filter, setFilter, history } = useDocs()
  const [toggled, setToggled] = useState<Record<string, boolean>>({})
  const needle = filter.trim().toLowerCase()
  const shown = (o: (typeof ops)[number]) =>
    !needle || `${o.summary} ${o.path} ${o.method} ${o.id}`.toLowerCase().includes(needle)
  const models = Object.keys(spec.components?.schemas ?? {}).length
  const visible = tags.map((t) => ({ ...t, ops: t.ops.filter(shown) })).filter((t) => t.ops.length)
  const here = route.kind === "op" ? route.op.id : ""
  const matches = (...parts: (string | undefined)[]) => !needle || parts.join(" ").toLowerCase().includes(needle)
  const rpcs = (protocols.grpc?.methods ?? []).filter((m) => matches(m.name, m.summary, m.route, m.kind))
  const tools = (protocols.mcp?.tools ?? []).filter((t) => matches(t.name, t.title, t.description, t.route))
  // The sidebar lists one protocol at a time; the page you navigate to picks it, the switch overrides it until you navigate again.
  const modes = ["rest", ...(protocols.grpc ? ["grpc"] : []), ...(protocols.mcp ? ["mcp"] : [])]
  const routeMode = route.kind === "grpc" || route.kind === "rpc" ? "grpc" : route.kind === "mcp" || route.kind === "tool" ? "mcp" : route.kind === "op" || route.kind === "tag" ? "rest" : null
  const [mode, setMode] = useState(routeMode ?? "rest")
  useEffect(() => {
    if (routeMode) setMode(routeMode)
  }, [route])
  // A long list opens only the group you are in, so the groups read as a table of contents; a short one stays open.
  const roomy = visible.reduce((n, t) => n + t.ops.length, 0) <= 12
  const isOpen = (key: string, current: boolean) => toggled[key] ?? (!!needle || roomy || current)
  const flip = (key: string, current: boolean) => setToggled((t) => ({ ...t, [key]: !isOpen(key, current) }))
  return (
    <Sidebar>
      <SidebarHeader className="gap-3">
        <SidebarMenu>
          <SidebarMenuItem>
            <SidebarMenuButton size="lg" onClick={() => go("introduction")}>
              <AnchorIcon />
              <span className="grid flex-1 text-left leading-tight">
                <span className="truncate font-semibold">{spec.info.title}</span>
                <span className="truncate font-mono text-xs text-muted-foreground">v{spec.info.version}</span>
              </span>
            </SidebarMenuButton>
          </SidebarMenuItem>
        </SidebarMenu>
        {modes.length > 1 && (
          <ToggleGroup variant="outline" size="sm" value={[mode]} onValueChange={(v) => v[0] && setMode(v[0] as string)} className="w-full" aria-label="Protocol">
            {modes.map((m) => (
              <ToggleGroupItem key={m} value={m} className="flex-1">
                {{ rest: "REST", grpc: "gRPC", mcp: "MCP" }[m]}
              </ToggleGroupItem>
            ))}
          </ToggleGroup>
        )}
        <SidebarInput placeholder="Filter operations…" value={filter} onChange={(e) => setFilter(e.target.value)} aria-label="Filter operations" />
      </SidebarHeader>
      <SidebarContent>
        <SidebarGroup>
          <SidebarGroupContent>
            <SidebarMenu>
              <SidebarMenuItem>
                <SidebarMenuButton isActive={route.kind === "overview"} onClick={() => go("introduction")}>
                  <HomeIcon />
                  Overview
                </SidebarMenuButton>
              </SidebarMenuItem>
              {models > 0 && (
                <SidebarMenuItem>
                  <SidebarMenuButton isActive={route.kind === "models" || route.kind === "model"} onClick={() => go("models")}>
                    <BoxesIcon />
                    Models
                  </SidebarMenuButton>
                  <SidebarMenuBadge>{models}</SidebarMenuBadge>
                </SidebarMenuItem>
              )}
              <SidebarMenuItem>
                <SidebarMenuButton isActive={route.kind === "history"} onClick={() => go("history")}>
                  <HistoryIcon />
                  History
                </SidebarMenuButton>
                {history.length > 0 && <SidebarMenuBadge>{history.length}</SidebarMenuBadge>}
              </SidebarMenuItem>
            </SidebarMenu>
          </SidebarGroupContent>
        </SidebarGroup>
        {mode === "rest" && visible.map((tag) => {
          const key = tag.name || "Operations"
          const current = route.kind === "tag" ? route.tag.name === tag.name : tag.ops.some((o) => o.id === here)
          return (
            <NavGroup
              key={key}
              name={key}
              href={tag.name ? hrefOf(`tag/${tag.name}`) : undefined}
              count={tag.ops.length}
              open={isOpen(key, current)}
              onToggle={() => flip(key, current)}
              className="capitalize"
            >
              {tag.ops.map((op) => (
                <SidebarMenuItem key={op.id}>
                  <SidebarMenuButton isActive={here === op.id} onClick={() => go(op.id)} className={op.deprecated ? "line-through" : undefined}>
                    <Method method={op.method} className="w-14 justify-center" />
                    <span className="truncate">{op.summary || op.path}</span>
                  </SidebarMenuButton>
                </SidebarMenuItem>
              ))}
            </NavGroup>
          )
        })}
        {mode === "grpc" && (
          <SidebarGroup>
            <SidebarGroupLabel render={<a href={hrefOf("grpc")} />}>
              gRPC overview
              <span className="ms-1.5 font-mono text-[0.65rem] font-normal opacity-60">{rpcs.length}</span>
            </SidebarGroupLabel>
            <SidebarGroupContent>
              <SidebarMenu>
                {rpcs.map((m) => (
                  <SidebarMenuItem key={m.name}>
                    <SidebarMenuButton isActive={route.kind === "rpc" && route.rpc.name === m.name} onClick={() => go(grpcID(m.name))}>
                      <KindBadge kind={m.kind} className="w-14 justify-center" />
                      <span className="truncate">{m.summary || m.name}</span>
                    </SidebarMenuButton>
                  </SidebarMenuItem>
                ))}
              </SidebarMenu>
            </SidebarGroupContent>
          </SidebarGroup>
        )}
        {mode === "mcp" && (
          <SidebarGroup>
            <SidebarGroupLabel render={<a href={hrefOf("mcp")} />}>
              MCP overview
              <span className="ms-1.5 font-mono text-[0.65rem] font-normal opacity-60">{tools.length}</span>
            </SidebarGroupLabel>
            <SidebarGroupContent>
              <SidebarMenu>
                {tools.map((t) => (
                  <SidebarMenuItem key={t.name}>
                    <SidebarMenuButton isActive={route.kind === "tool" && route.tool.name === t.name} onClick={() => go(toolID(t.name))}>
                      <ToolBadge className="w-14 justify-center" />
                      <span className="truncate">{t.title || t.name}</span>
                    </SidebarMenuButton>
                  </SidebarMenuItem>
                ))}
              </SidebarMenu>
            </SidebarGroupContent>
          </SidebarGroup>
        )}
        {{ rest: visible, grpc: rpcs, mcp: tools }[mode]?.length === 0 && <p className="px-4 py-6 text-center text-sm text-muted-foreground">No match.</p>}
      </SidebarContent>
      <SidebarFooter>
        <p className="px-2 text-xs text-muted-foreground">
          Powered by <span className="font-medium text-foreground">kiban</span>
        </p>
      </SidebarFooter>
      <SidebarRail />
    </Sidebar>
  )
}
