
export type Schema = {
  $ref?: string
  type?: string | string[]
  format?: string
  description?: string
  items?: Schema
  properties?: Record<string, Schema>
  additionalProperties?: Schema | boolean
  required?: string[]
  enum?: unknown[]
  const?: unknown
  default?: unknown
  examples?: unknown[]
  minimum?: number
  maximum?: number
  exclusiveMinimum?: number
  exclusiveMaximum?: number
  minLength?: number
  maxLength?: number
  minItems?: number
  maxItems?: number
  multipleOf?: number
  uniqueItems?: boolean
  pattern?: string
  anyOf?: Schema[]
  oneOf?: Schema[]
  allOf?: Schema[]
  deprecated?: boolean
}

export type Param = {
  name: string
  in: "path" | "query" | "header" | "cookie"
  required?: boolean
  description?: string
  schema?: Schema
}

export type Content = Record<string, { schema?: Schema }>

export type Response = {
  description?: string
  headers?: Record<string, { schema?: Schema; description?: string }>
  content?: Content
}

export type Requirement = Record<string, string[]>

export type Operation = {
  operationId?: string
  summary?: string
  description?: string
  tags?: string[]
  deprecated?: boolean
  security?: Requirement[]
  parameters?: Param[]
  requestBody?: { required?: boolean; content: Content }
  responses?: Record<string, Response>
}

export type SecurityScheme = {
  type: string
  scheme?: string
  name?: string
  in?: "header" | "query" | "cookie"
  description?: string
}

export type Spec = {
  openapi: string
  info: { title: string; version: string; description?: string }
  servers?: { url: string; description?: string }[]
  security?: Requirement[]
  tags?: { name: string; description?: string }[]
  paths?: Record<string, Record<string, Operation>>
  components?: {
    schemas?: Record<string, Schema>
    securitySchemes?: Record<string, SecurityScheme>
  }
}

export type Op = Operation & { method: string; path: string; id: string }

export type Tag = { name: string; description?: string; ops: Op[] }

const methods = ["get", "post", "put", "patch", "delete", "head", "options", "trace"]

export function groupOperations(spec: Spec): Tag[] {
  const tags = new Map<string, Tag>([["", { name: "", ops: [] }]])
  for (const t of spec.tags ?? []) tags.set(t.name, { ...t, ops: [] })
  for (const [path, item] of Object.entries(spec.paths ?? {})) {
    for (const method of methods) {
      const op = item[method]
      if (!op) continue
      const full: Op = { ...op, method, path, id: `op/${op.operationId ?? `${method}-${path}`}` }
      for (const name of op.tags?.length ? op.tags : [""]) {
        if (!tags.has(name)) tags.set(name, { name, ops: [] })
        tags.get(name)!.ops.push(full)
      }
    }
  }
  return [...tags.values()].filter((t) => t.ops.length > 0)
}

const refPrefix = "#/components/schemas/"

export const refName = (s?: Schema) => (s?.$ref?.startsWith(refPrefix) ? s.$ref.slice(refPrefix.length) : undefined)

export function resolve(spec: Spec, s?: Schema): Schema {
  for (let i = 0; s?.$ref && i < 32; i++) s = spec.components?.schemas?.[refName(s) ?? ""] ?? {}
  return s ?? {}
}

function variants(s: Schema): { list: Schema[]; nullable: boolean } {
  const alts = s.anyOf ?? s.oneOf
  if (alts) {
    const list = alts.filter((a) => a.type !== "null")
    return { list, nullable: list.length < alts.length }
  }
  if (Array.isArray(s.type)) {
    const types = s.type.filter((t) => t !== "null")
    return { list: types.map((t) => ({ ...s, type: t })), nullable: types.length < s.type.length }
  }
  return { list: [s], nullable: false }
}

export const isNullable = (s?: Schema) => (s ? variants(s).nullable : false)

export function single(spec: Spec, s: Schema): Schema {
  const { list } = variants(s)
  return list.length === 1 && list[0] !== s ? resolve(spec, list[0]) : resolve(spec, s)
}

export function typeLabel(spec: Spec, s?: Schema, depth = 0): string {
  if (!s) return "any"
  const name = refName(s)
  if (name) return name
  if (depth > 8) return "…"
  const { list } = variants(s)
  if (list.length !== 1 || list[0] !== s) return list.map((v) => typeLabel(spec, v, depth + 1)).join(" | ") || "null"
  if (s.allOf) return s.allOf.map((v) => typeLabel(spec, v, depth + 1)).join(" & ")
  switch (s.type) {
    case "array":
      return `${typeLabel(spec, s.items, depth + 1)}[]`
    case "object":
      if (!s.properties && typeof s.additionalProperties === "object")
        return `map<string, ${typeLabel(spec, s.additionalProperties, depth + 1)}>`
      return "object"
    case undefined:
      return s.properties ? "object" : "any"
    default:
      return s.type as string
  }
}

export function constraints(s: Schema): string[] {
  const out: string[] = []
  const add = (label: string, v: unknown) => v !== undefined && out.push(`${label} ${String(v)}`)
  if (s.format) out.push(s.format)
  add("≥", s.minimum)
  add("≤", s.maximum)
  add(">", s.exclusiveMinimum)
  add("<", s.exclusiveMaximum)
  add("multiple of", s.multipleOf)
  add("min length", s.minLength)
  add("max length", s.maxLength)
  add("min items", s.minItems)
  add("max items", s.maxItems)
  if (s.uniqueItems) out.push("unique")
  add("pattern", s.pattern)
  return out
}

export function children(spec: Spec, s?: Schema): Schema | undefined {
  if (!s) return undefined
  let r = single(spec, s)
  if (r.type === "array" && r.items) r = single(spec, r.items)
  if (r.type === "object" && typeof r.additionalProperties === "object" && !r.properties)
    r = single(spec, r.additionalProperties)
  return r.properties ? r : undefined
}

export function example(spec: Spec, s: Schema | undefined, seen: string[] = []): unknown {
  if (!s) return null
  const name = refName(s)
  if (name) {
    if (seen.includes(name)) return {}
    return example(spec, resolve(spec, s), [...seen, name])
  }
  if (s.examples?.length) return s.examples[0]
  if (s.const !== undefined) return s.const
  if (s.default !== undefined) return s.default
  if (s.enum?.length) return s.enum[0]
  const { list } = variants(s)
  if (list[0] !== s) return list.length ? example(spec, list[0], seen) : null
  if (s.allOf)
    return Object.assign({}, ...s.allOf.map((v) => example(spec, v, seen)).filter((v) => v && typeof v === "object"))
  switch (s.type ?? (s.properties ? "object" : undefined)) {
    case "object": {
      if (!s.properties && typeof s.additionalProperties === "object")
        return { key: example(spec, s.additionalProperties, seen) }
      const out: Record<string, unknown> = {}
      for (const [k, v] of Object.entries(s.properties ?? {})) out[k] = example(spec, v, seen)
      return out
    }
    case "array":
      return [example(spec, s.items, seen)]
    case "integer":
      return s.minimum ?? (s.exclusiveMinimum !== undefined ? s.exclusiveMinimum + 1 : 1)
    case "number":
      return s.minimum ?? 1.5
    case "boolean":
      return true
    case "string":
      return stringExample(s)
  }
  return null
}

function stringExample(s: Schema): string {
  const byFormat: Record<string, string> = {
    "date-time": "2026-01-01T00:00:00Z",
    date: "2026-01-01",
    time: "12:00:00",
    duration: "PT1H",
    email: "ada@example.com",
    uri: "https://example.com",
    url: "https://example.com",
    uuid: "123e4567-e89b-12d3-a456-426614174000",
    ipv4: "192.0.2.1",
    ipv6: "2001:db8::1",
    byte: "aGVsbG8=",
    binary: "",
  }
  const v = byFormat[s.format ?? ""] ?? "string"
  return s.minLength && v.length < s.minLength ? v.padEnd(s.minLength, "x") : v
}

export const scalarText = (v: unknown) =>
  Array.isArray(v) ? v.map(String).join(",") : v === null || v === undefined ? "" : String(v)

export const requirements = (spec: Spec, op: Operation) => op.security ?? spec.security ?? []

export function preferredMedia(content?: Content): string | undefined {
  const types = Object.keys(content ?? {})
  return types.find((t) => t === "application/json") ?? types.find((t) => t.endsWith("+json")) ?? types[0]
}

export const statusTone = (code: string) =>
  code.startsWith("2") ? "success" : code.startsWith("3") ? "info" : code.startsWith("4") || code.startsWith("5") || code === "default" ? "error" : "info"
