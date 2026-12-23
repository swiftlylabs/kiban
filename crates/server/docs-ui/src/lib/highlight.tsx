import type { ReactNode } from "react"

const keywords: Record<string, string> = {
  javascript: "const|let|await|async|new|return|function|true|false|null|undefined",
  python: "import|from|print|True|False|None|open|def|return",
  go: "package|import|func|var|defer|if|for|break|return|nil|err|panic|true|false",
  proto: "syntax|package|service|rpc|returns|stream|message|repeated|optional|map|string|bytes|bool|int32|int64|uint32|uint64|float|double",
  json: "true|false|null",
  shell: "curl|grpcurl|claude",
  http: "HTTP\\/1\\.1|GET|POST|PUT|PATCH|DELETE|HEAD|OPTIONS",
}

const tone: Record<string, string> = {
  str: "text-emerald-700 dark:text-emerald-300",
  key: "text-sky-700 dark:text-sky-300",
  num: "text-amber-700 dark:text-amber-300",
  kw: "text-violet-700 dark:text-violet-300",
  flag: "text-violet-700 dark:text-violet-300",
  com: "text-muted-foreground italic",
  head: "text-sky-700 dark:text-sky-300",
}

function pattern(lang: string) {
  const parts = [
    String.raw`(?<str>"(?:[^"\\\n]|\\.)*"|'(?:[^'\\\n]|\\.)*'|` + "`[^`]*`)",
    String.raw`(?<num>(?<![\w.])-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?(?![\w.]))`,
    String.raw`(?<kw>\b(?:${keywords[lang] ?? ""})\b)`,
  ]
  if (lang === "shell") parts.push(String.raw`(?<flag>(?<=\s)--?[A-Za-z][\w-]*)`)
  if (lang === "javascript" || lang === "go" || lang === "proto") parts.push(String.raw`(?<com>\/\/[^\n]*)`)
  if (lang === "python") parts.push(String.raw`(?<com>#[^\n]*)`)
  if (lang === "http") parts.push(String.raw`(?<head>^[\w-]+(?=:))`)
  return new RegExp(parts.join("|"), lang === "http" ? "gm" : "g")
}

export function highlight(code: string, lang: string): ReactNode[][] {
  const lines: ReactNode[][] = [[]]
  const push = (text: string, cls?: string) => {
    text.split("\n").forEach((part, i) => {
      if (i > 0) lines.push([])
      if (part) lines[lines.length - 1].push(cls ? <span key={lines[lines.length - 1].length} className={cls}>{part}</span> : part)
    })
  }
  let last = 0
  for (const m of code.matchAll(pattern(lang))) {
    const kind = Object.entries(m.groups ?? {}).find(([, v]) => v !== undefined)?.[0]
    if (!kind || m.index === undefined) continue
    push(code.slice(last, m.index))
    const isKey = kind === "str" && /^\s*:/.test(code.slice(m.index + m[0].length))
    push(m[0], tone[isKey ? "key" : kind])
    last = m.index + m[0].length
  }
  push(code.slice(last))
  return lines
}
