import { useState } from "react"
import { ChevronRightIcon } from "lucide-react"
import { cn } from "@/lib/utils"
import { type Schema, children, constraints, isNullable, refName, single, typeLabel } from "@/lib/openapi"
import { useDocs } from "@/lib/state"
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from "@/components/ui/collapsible"
import { Markdown } from "@/components/bits"

export function Properties({ schema, seen = [], className }: { schema: Schema; seen?: string[]; className?: string }) {
  const { spec } = useDocs()
  const props = Object.entries(schema.properties ?? {})
  const extra = typeof schema.additionalProperties === "object" ? schema.additionalProperties : undefined
  if (!props.length && !extra) return <p className="py-3 text-sm text-muted-foreground">No fields.</p>
  return (
    <div className={cn("divide-y", className)}>
      {props.map(([name, s]) => (
        <Property key={name} name={name} schema={s} required={schema.required?.includes(name)} seen={seen} />
      ))}
      {extra && <Property name="{key}" schema={extra} seen={seen} note={`Any other key, of type ${typeLabel(spec, extra)}.`} />}
    </div>
  )
}

export function Property({
  name,
  schema,
  required,
  seen = [],
  note,
}: {
  name: string
  schema?: Schema
  required?: boolean
  seen?: string[]
  note?: string
}) {
  const { spec } = useDocs()
  const s = single(spec, schema ?? {})
  const nested = children(spec, schema)
  const ref = refName(schema) ?? refName(s.items)
  const recursive = !!ref && seen.includes(ref)
  return (
    <div className="py-3">
      <div className="flex flex-wrap items-baseline gap-x-2 gap-y-1">
        <code className="font-mono text-sm font-semibold text-foreground">{name}</code>
        <span className="font-mono text-xs text-muted-foreground">
          {typeLabel(spec, schema)}
          {isNullable(schema) && " | null"}
        </span>
        {constraints(s).map((c) => (
          <span key={c} className="rounded-sm bg-muted px-1.5 py-0.5 font-mono text-[0.7rem] text-muted-foreground">
            {c}
          </span>
        ))}
        {required && <span className="text-xs font-medium text-rose-600 dark:text-rose-400">required</span>}
        {s.deprecated && <span className="text-xs font-medium text-amber-600 dark:text-amber-400">deprecated</span>}
      </div>
      <Markdown text={schema?.description ?? s.description ?? note} className="mt-1" />
      {s.enum && (
        <div className="mt-2 flex flex-wrap items-center gap-1.5 text-xs text-muted-foreground">
          Values:
          {s.enum.map((v) => (
            <code key={String(v)} className="rounded-sm bg-muted px-1.5 py-0.5 font-mono text-foreground">
              {JSON.stringify(v)}
            </code>
          ))}
        </div>
      )}
      {s.default !== undefined && (
        <div className="mt-1 text-xs text-muted-foreground">
          Default: <code className="font-mono text-foreground">{JSON.stringify(s.default)}</code>
        </div>
      )}
      {nested && !recursive && <Children schema={nested} seen={ref ? [...seen, ref] : seen} />}
      {recursive && <p className="mt-1 text-xs text-muted-foreground">Same fields as {ref} above.</p>}
    </div>
  )
}

function Children({ schema, seen }: { schema: Schema; seen: string[] }) {
  const [open, setOpen] = useState(false)
  return (
    <Collapsible open={open} onOpenChange={setOpen} className="mt-2">
      <CollapsibleTrigger className="inline-flex items-center gap-1 rounded-full border px-2.5 py-0.5 text-xs text-muted-foreground transition-colors hover:bg-muted hover:text-foreground">
        <ChevronRightIcon className={cn("size-3 transition-transform", open && "rotate-90")} />
        {open ? "Hide" : "Show"} child attributes
      </CollapsibleTrigger>
      <CollapsibleContent>
        <div className="mt-2 rounded-lg border px-3">
          <Properties schema={schema} seen={seen} />
        </div>
      </CollapsibleContent>
    </Collapsible>
  )
}

export function SchemaBody({ schema }: { schema?: Schema }) {
  const { spec } = useDocs()
  const obj = children(spec, schema)
  const ref = refName(schema)
  if (obj && single(spec, schema ?? {}).type !== "array") return <Properties schema={obj} seen={ref ? [ref] : []} />
  return <Property name="body" schema={schema} />
}
