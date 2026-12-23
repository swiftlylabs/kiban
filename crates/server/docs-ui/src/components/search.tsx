import { BotIcon, BoxesIcon, HistoryIcon, HomeIcon, NetworkIcon } from "lucide-react"
import { grpcID, toolID } from "@/lib/protocols"
import { useDocs } from "@/lib/state"
import { CommandDialog, CommandEmpty, CommandGroup, CommandInput, CommandItem, CommandList } from "@/components/ui/command"
import { KindBadge, Method, ToolBadge } from "@/components/bits"

export function Search({ open, onOpenChange }: { open: boolean; onOpenChange: (open: boolean) => void }) {
  const { spec, protocols, tags, go, history } = useDocs()
  const pick = (id: string) => {
    onOpenChange(false)
    go(id)
  }
  return (
    <CommandDialog open={open} onOpenChange={onOpenChange} title="Search" description="Find an operation, a model or a page" className="sm:max-w-xl">
      <CommandInput placeholder="Search operations, models and pages…" />
      <CommandList className="max-h-96">
        <CommandEmpty>No results.</CommandEmpty>
        <CommandGroup heading="Pages">
          <CommandItem value="page overview introduction" onSelect={() => pick("introduction")}>
            <HomeIcon />
            Overview
          </CommandItem>
          {protocols.grpc && (
            <CommandItem value="page grpc" onSelect={() => pick("grpc")}>
              <NetworkIcon />
              gRPC
            </CommandItem>
          )}
          {protocols.mcp && (
            <CommandItem value="page mcp" onSelect={() => pick("mcp")}>
              <BotIcon />
              MCP
            </CommandItem>
          )}
          <CommandItem value="page models" onSelect={() => pick("models")}>
            <BoxesIcon />
            Models
          </CommandItem>
          <CommandItem value="page history requests sent" onSelect={() => pick("history")}>
            <HistoryIcon />
            History {history.length > 0 && <span className="text-muted-foreground">({history.length})</span>}
          </CommandItem>
        </CommandGroup>
        {tags.map((tag) => (
          <CommandGroup key={tag.name} heading={tag.name || "Operations"}>
            {tag.ops.map((op) => (
              <CommandItem key={tag.name + op.id} value={`${tag.name} ${op.id} ${op.method} ${op.path} ${op.summary ?? ""}`} onSelect={() => pick(op.id)}>
                <Method method={op.method} className="w-14 justify-center" />
                <span className="min-w-0 flex-1 truncate">{op.summary || op.path}</span>
                <span className="truncate font-mono text-xs text-muted-foreground">{op.path}</span>
              </CommandItem>
            ))}
          </CommandGroup>
        ))}
        {protocols.grpc && (
          <CommandGroup heading="gRPC">
            {protocols.grpc.methods.map((m) => (
              <CommandItem key={m.name} value={`grpc ${m.name} ${m.kind} ${m.route ?? ""} ${m.summary ?? ""}`} onSelect={() => pick(grpcID(m.name))}>
                <KindBadge kind={m.kind} className="w-14 justify-center" />
                <span className="min-w-0 flex-1 truncate">{m.summary || m.name}</span>
                <span className="truncate font-mono text-xs text-muted-foreground">{m.name}</span>
              </CommandItem>
            ))}
          </CommandGroup>
        )}
        {protocols.mcp && (
          <CommandGroup heading="MCP">
            {protocols.mcp.tools.map((t) => (
              <CommandItem key={t.name} value={`mcp tool ${t.name} ${t.title ?? ""} ${t.description ?? ""}`} onSelect={() => pick(toolID(t.name))}>
                <ToolBadge className="w-14 justify-center" />
                <span className="min-w-0 flex-1 truncate">{t.title || t.name}</span>
                <span className="truncate font-mono text-xs text-muted-foreground">{t.name}</span>
              </CommandItem>
            ))}
          </CommandGroup>
        )}
        {spec.components?.schemas && (
          <CommandGroup heading="Models">
            {Object.keys(spec.components.schemas).sort().map((m) => (
              <CommandItem key={m} value={`model ${m}`} onSelect={() => pick(`model/${m}`)}>
                <span className="font-mono text-xs">{m}</span>
              </CommandItem>
            ))}
          </CommandGroup>
        )}
      </CommandList>
    </CommandDialog>
  )
}
