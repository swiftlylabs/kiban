import type { ReactNode } from "react"
import { cn } from "@/lib/utils"
import { highlight } from "@/lib/highlight"
import type { Kind } from "@/lib/protocols"
import { Badge } from "@/components/ui/badge"
import {
  CodeBlock,
  CodeBlockActions,
  CodeBlockContent,
  CodeBlockCopyButton,
  CodeBlockHeader,
  CodeBlockLine,
  CodeBlockTitle,
} from "@/components/ui/code-block"

const methodVariant = { get: "secondary", post: "default", delete: "destructive" } as const

export const Method = ({ method, className }: { method: string; className?: string }) => (
  <Badge
    variant={methodVariant[method.toLowerCase() as keyof typeof methodVariant] ?? "outline"}
    className={cn("font-mono uppercase", className)}
  >
    {method}
  </Badge>
)

export function KindBadge({ kind, className }: { kind: Kind; className?: string }) {
  return (
    <Badge variant={kind === "unary" ? "secondary" : "default"} className={cn("font-mono uppercase", className)}>
      {kind}
    </Badge>
  )
}

export const ToolBadge = ({ className }: { className?: string }) => (
  <Badge variant="secondary" className={cn("font-mono uppercase", className)}>
    tool
  </Badge>
)

export const Status = ({ code, ok, className }: { code: string | number; ok?: boolean; className?: string }) => {
  const c = String(code)
  const good = ok ?? c.startsWith("2")
  return (
    <Badge variant={good ? "default" : ok === undefined && !/^[45]|^default$|^0$/.test(c) ? "secondary" : "destructive"} className={cn("font-mono", className)}>
      {c === "0" ? "failed" : c}
    </Badge>
  )
}

export const Path = ({ path, className }: { path: string; className?: string }) => (
  <code className={cn("font-mono break-all", className)}>{path}</code>
)

export function Code({
  code,
  lang,
  title,
  actions,
  className,
  footer,
}: {
  code: string
  lang: string
  title?: ReactNode
  actions?: ReactNode
  className?: string
  footer?: ReactNode
}) {
  return (
    <CodeBlock size="sm" className={className}>
      {(title || actions) && (
        <CodeBlockHeader className="border-b pb-2.5">
          {title && <CodeBlockTitle className="flex min-w-0 items-center gap-2">{title}</CodeBlockTitle>}
          <CodeBlockActions>
            {actions}
            <CodeBlockCopyButton value={code} />
          </CodeBlockActions>
        </CodeBlockHeader>
      )}
      <CodeBlockContent className="max-h-[26rem]">
        {highlight(code, lang).map((line, i) => (
          <CodeBlockLine key={i}>{line}</CodeBlockLine>
        ))}
      </CodeBlockContent>
      {!title && !actions && (
        <CodeBlockActions>
          <CodeBlockCopyButton value={code} />
        </CodeBlockActions>
      )}
      {footer}
    </CodeBlock>
  )
}

export function Markdown({ text, className }: { text?: string; className?: string }) {
  if (!text) return null
  const blocks = text.trim().split(/\n\s*\n/)
  return (
    <div className={cn("space-y-3 text-sm leading-relaxed text-muted-foreground", className)}>
      {blocks.map((block, i) => {
        const lines = block.split("\n")
        if (lines.every((l) => /^\s*[-*]\s+/.test(l)))
          return (
            <ul key={i} className="list-disc space-y-1 ps-5">
              {lines.map((l, j) => (
                <li key={j}>{inline(l.replace(/^\s*[-*]\s+/, ""))}</li>
              ))}
            </ul>
          )
        return <p key={i}>{inline(block)}</p>
      })}
    </div>
  )
}

function inline(text: string): ReactNode[] {
  const out: ReactNode[] = []
  const re = /`([^`]+)`|\*\*([^*]+)\*\*|\*([^*]+)\*|\[([^\]]+)\]\(([^)\s]+)\)/g
  let last = 0
  for (const m of text.matchAll(re)) {
    out.push(text.slice(last, m.index))
    const key = out.length
    if (m[1]) out.push(<code key={key} className="rounded bg-muted px-1 py-0.5 font-mono text-[0.85em] text-foreground">{m[1]}</code>)
    else if (m[2]) out.push(<strong key={key} className="font-semibold text-foreground">{m[2]}</strong>)
    else if (m[3]) out.push(<em key={key}>{m[3]}</em>)
    else if (/^(https?:|mailto:|\/|#)/.test(m[5]))
      out.push(<a key={key} href={m[5]} className="text-foreground underline underline-offset-4">{m[4]}</a>)
    else out.push(m[4])
    last = m.index! + m[0].length
  }
  out.push(text.slice(last))
  return out
}
