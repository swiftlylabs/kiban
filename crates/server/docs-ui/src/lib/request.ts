import {
  type Op,
  type Schema,
  type SecurityScheme,
  type Spec,
  example,
  preferredMedia,
  requirements,
  resolve,
  scalarText,
} from "@/lib/openapi"

export type Credentials = Record<string, { token?: string; user?: string; pass?: string }>

export type Inputs = {
  path: Record<string, string>
  query: Record<string, string>
  header: Record<string, string>
  media?: string
  body: string
  form: Record<string, string | File>
}

export type FormField = { name: string; value: string; file?: File }

export type Req = {
  method: string
  url: string
  headers: [string, string][]
  media?: string
  body?: string
  form?: FormField[]
}

export const formMedia = (m?: string) => m === "multipart/form-data" || m === "application/x-www-form-urlencoded"

export function binaryField(spec: Spec, s?: Schema) {
  let r = resolve(spec, s)
  if (r.type === "array" && r.items) r = resolve(spec, r.items)
  return r.type === "string" && r.format === "binary"
}

export function exampleInputs(spec: Spec, op: Op, media?: string): Inputs {
  const inputs: Inputs = { path: {}, query: {}, header: {}, body: "", form: {} }
  for (const p of op.parameters ?? []) {
    if (p.in !== "path" && !p.required) continue
    if (p.in === "path" || p.in === "query" || p.in === "header") inputs[p.in][p.name] = scalarText(example(spec, p.schema))
  }
  const content = op.requestBody?.content
  inputs.media = media ?? preferredMedia(content)
  const schema = inputs.media ? content?.[inputs.media]?.schema : undefined
  if (formMedia(inputs.media)) {
    for (const [k, v] of Object.entries(resolve(spec, schema).properties ?? {}))
      inputs.form[k] = binaryField(spec, v) ? "" : scalarText(example(spec, v))
  } else if (inputs.media && !inputs.media.includes("protobuf") && inputs.media !== "application/octet-stream") {
    inputs.body = JSON.stringify(example(spec, schema), null, 2)
  }
  return inputs
}

export function serverURLs(spec: Spec): { url: string; description?: string }[] {
  const here = new URL(".", window.location.href).href.replace(/\/$/, "")
  const list = (spec.servers ?? []).map((s) => ({ ...s, url: new URL(s.url, window.location.href).href.replace(/\/$/, "") }))
  return list.length ? list : [{ url: here, description: "This server" }]
}

const placeholder: Record<string, string> = { bearer: "<token>", basic: "<credentials>", apiKey: "<api-key>" }

function applyAuth(spec: Spec, op: Op, creds: Credentials, fill: boolean, headers: [string, string][], query: URLSearchParams) {
  const reqs = requirements(spec, op)
  const req = reqs.find((r) => Object.keys(r).length > 0)
  if (!req) return
  for (const name of Object.keys(req)) {
    const scheme = spec.components?.securitySchemes?.[name]
    if (!scheme) continue
    const c = creds[name] ?? {}
    const kind = schemeKind(scheme)
    if (kind === "basic") {
      const v = c.user || c.pass ? btoa(`${c.user ?? ""}:${c.pass ?? ""}`) : fill ? placeholder.basic : ""
      if (v) headers.push(["Authorization", `Basic ${v}`])
      continue
    }
    const v = c.token || (fill ? placeholder[kind] : "")
    if (!v) continue
    if (kind === "bearer") headers.push(["Authorization", `Bearer ${v}`])
    else if (scheme.in === "query") query.set(scheme.name ?? name, v)
    else if (scheme.in === "cookie") headers.push(["Cookie", `${scheme.name ?? name}=${v}`])
    else headers.push([scheme.name ?? name, v])
  }
}

export function schemeKind(s: SecurityScheme): "bearer" | "basic" | "apiKey" {
  if (s.type === "apiKey") return "apiKey"
  if (s.type === "http" && s.scheme?.toLowerCase() === "basic") return "basic"
  return "bearer"
}

export function buildRequest(spec: Spec, op: Op, base: string, inputs: Inputs, creds: Credentials, fill: boolean): Req {
  const path = op.path.replace(/\{([^}]+)\}/g, (_, name: string) => {
    const v = inputs.path[name]
    return v ? encodeURIComponent(v).replace(/%2F/gi, "/") : `{${name}}`
  })
  const query = new URLSearchParams()
  for (const [k, v] of Object.entries(inputs.query)) if (v !== "") query.append(k, v)
  const headers: [string, string][] = Object.entries(inputs.header).filter(([, v]) => v !== "")
  applyAuth(spec, op, creds, fill, headers, query)
  const qs = query.toString()
  const req: Req = { method: op.method.toUpperCase(), url: base + path + (qs ? `?${qs}` : ""), headers }
  if (!op.requestBody || !inputs.media) return req
  req.media = inputs.media
  if (formMedia(inputs.media)) {
    req.form = Object.entries(inputs.form).flatMap(([name, v]) =>
      v instanceof File ? [{ name, value: v.name, file: v }] : v === "" ? [] : [{ name, value: v }],
    )
    if (fill) {
      const schema = resolve(spec, op.requestBody.content[inputs.media]?.schema)
      for (const [name, s] of Object.entries(schema.properties ?? {}))
        if (binaryField(spec, s) && !req.form.some((f) => f.name === name)) req.form.push({ name, value: "", file: new File([], "file") })
    }
    if (inputs.media === "multipart/form-data") return req
  } else {
    req.body = inputs.body
  }
  req.headers.push(["Content-Type", inputs.media])
  return req
}

export const clients = [
  { id: "shell", label: "Shell", lib: "curl", lang: "shell" },
  { id: "javascript", label: "JavaScript", lib: "fetch", lang: "javascript" },
  { id: "python", label: "Python", lib: "requests", lang: "python" },
  { id: "go", label: "Go", lib: "net/http", lang: "go" },
  { id: "http", label: "HTTP", lib: "HTTP/1.1", lang: "http" },
] as const

export type ClientID = (typeof clients)[number]["id"]

const sq = (s: string) => `'${s.replace(/'/g, `'\\''`)}'`
const dq = (s: string) => JSON.stringify(s)
const parsed = (text?: string): { ok: true; value: unknown } | { ok: false } => {
  try {
    return text ? { ok: true, value: JSON.parse(text) } : { ok: false }
  } catch {
    return { ok: false }
  }
}
const isJSON = (m?: string) => !!m && (m === "application/json" || m.endsWith("+json"))
const urlencoded = (form: FormField[]) => new URLSearchParams(form.map((f) => [f.name, f.value])).toString()

export function snippet(client: ClientID, r: Req): string {
  switch (client) {
    case "shell":
      return curl(r)
    case "javascript":
      return javascript(r)
    case "python":
      return python(r)
    case "go":
      return golang(r)
    case "http":
      return http(r)
  }
}

function curl(r: Req) {
  const lines = [`curl ${sq(r.url)}`]
  if (r.method !== "GET") lines.push(`--request ${r.method}`)
  for (const [k, v] of r.headers) lines.push(`--header ${sq(`${k}: ${v}`)}`)
  if (r.form && r.media === "multipart/form-data")
    for (const f of r.form) lines.push(`--form ${sq(f.file ? `${f.name}=@${f.value || "path/to/file"}` : `${f.name}=${f.value}`)}`)
  else if (r.form) lines.push(`--data ${sq(urlencoded(r.form))}`)
  else if (r.body !== undefined) lines.push(`--data ${sq(r.body)}`)
  return lines.join(" \\\n  ")
}

function javascript(r: Req) {
  const out: string[] = []
  const opts: string[] = []
  if (r.method !== "GET") opts.push(`method: ${dq(r.method)}`)
  if (r.headers.length)
    opts.push(`headers: {\n${r.headers.map(([k, v]) => `    ${dq(k)}: ${dq(v)}`).join(",\n")}\n  }`)
  if (r.form && r.media === "multipart/form-data") {
    out.push("const form = new FormData()")
    for (const f of r.form) out.push(f.file ? `form.append(${dq(f.name)}, fileInput.files[0])` : `form.append(${dq(f.name)}, ${dq(f.value)})`)
    out.push("")
    opts.push("body: form")
  } else if (r.form) {
    opts.push(`body: ${dq(urlencoded(r.form))}`)
  } else if (r.body !== undefined) {
    const p = isJSON(r.media) ? parsed(r.body) : { ok: false as const }
    opts.push(p.ok ? `body: JSON.stringify(${JSON.stringify(p.value, null, 2).replace(/\n/g, "\n  ")})` : `body: ${dq(r.body)}`)
  }
  out.push(`const response = await fetch(${dq(r.url)}${opts.length ? `, {\n  ${opts.join(",\n  ")}\n}` : ""})`)
  out.push("", "const data = await response.json()")
  return out.join("\n")
}

function pyValue(v: unknown, indent = ""): string {
  if (v === null || v === undefined) return "None"
  if (v === true) return "True"
  if (v === false) return "False"
  if (typeof v === "string") return dq(v)
  if (typeof v !== "object") return String(v)
  const inner = indent + "    "
  if (Array.isArray(v)) return v.length ? `[\n${v.map((x) => inner + pyValue(x, inner)).join(",\n")},\n${indent}]` : "[]"
  const entries = Object.entries(v)
  return entries.length ? `{\n${entries.map(([k, x]) => `${inner}${dq(k)}: ${pyValue(x, inner)}`).join(",\n")},\n${indent}}` : "{}"
}

function python(r: Req) {
  const args = [dq(r.url)]
  if (r.headers.length) args.push(`headers=${pyValue(Object.fromEntries(r.headers), "    ")}`)
  if (r.form) {
    const fields = r.form.filter((f) => !f.file)
    const files = r.form.filter((f) => f.file)
    if (fields.length) args.push(`data=${pyValue(Object.fromEntries(fields.map((f) => [f.name, f.value])), "    ")}`)
    if (files.length) args.push(`files={${files.map((f) => `${dq(f.name)}: open(${dq(f.value || "file")}, "rb")`).join(", ")}}`)
  } else if (r.body !== undefined) {
    const p = isJSON(r.media) ? parsed(r.body) : { ok: false as const }
    args.push(p.ok ? `json=${pyValue(p.value, "    ")}` : `data=${dq(r.body)}`)
  }
  const method = r.method.toLowerCase()
  const call = ["get", "post", "put", "patch", "delete", "head", "options"].includes(method)
    ? `requests.${method}(`
    : `requests.request(${dq(r.method)}, `
  return `import requests\n\nresponse = ${call}\n    ${args.join(",\n    ")},\n)\n\nprint(response.status_code, response.text)`
}

function goString(s: string) {
  return s.includes("`") ? dq(s) : `\`${s}\``
}

function golang(r: Req) {
  const imports = new Set(["fmt", "io", "net/http"])
  const body: string[] = []
  let reader = "nil"
  if (r.form && r.media === "multipart/form-data") {
    imports.add("bytes").add("mime/multipart")
    body.push("var buf bytes.Buffer", "form := multipart.NewWriter(&buf)")
    for (const f of r.form) {
      if (f.file) {
        imports.add("os")
        body.push(
          `file, _ := os.Open(${dq(f.value || "file")})`,
          "defer file.Close()",
          `part, _ := form.CreateFormFile(${dq(f.name)}, file.Name())`,
          "io.Copy(part, file)",
        )
      } else body.push(`form.WriteField(${dq(f.name)}, ${dq(f.value)})`)
    }
    body.push("form.Close()", "")
    reader = "&buf"
  } else if (r.form || r.body !== undefined) {
    imports.add("strings")
    reader = `strings.NewReader(${goString(r.form ? urlencoded(r.form) : (r.body ?? ""))})`
  }
  body.push(`req, _ := http.NewRequest(${dq(r.method)}, ${dq(r.url)}, ${reader})`)
  for (const [k, v] of r.headers) body.push(`req.Header.Set(${dq(k)}, ${dq(v)})`)
  if (r.form && r.media === "multipart/form-data") body.push(`req.Header.Set("Content-Type", form.FormDataContentType())`)
  body.push(
    "",
    "res, err := http.DefaultClient.Do(req)",
    "if err != nil {",
    "\tpanic(err)",
    "}",
    "defer res.Body.Close()",
    "data, _ := io.ReadAll(res.Body)",
    "fmt.Println(res.Status, string(data))",
  )
  const imp = [...imports].sort().map((i) => `\t${dq(i)}`).join("\n")
  return `package main\n\nimport (\n${imp}\n)\n\nfunc main() {\n${body.map((l) => (l ? `\t${l}` : "")).join("\n")}\n}`
}

function http(r: Req) {
  const u = new URL(r.url)
  const lines = [`${r.method} ${u.pathname}${u.search} HTTP/1.1`, `Host: ${u.host}`]
  for (const [k, v] of r.headers) lines.push(`${k}: ${v}`)
  let body = r.body
  if (r.form && r.media === "multipart/form-data") {
    lines.push("Content-Type: multipart/form-data; boundary=boundary")
    body = r.form
      .map((f) => `--boundary\nContent-Disposition: form-data; name="${f.name}"${f.file ? `; filename="${f.value || "file"}"` : ""}\n\n${f.file ? "<file contents>" : f.value}`)
      .concat("--boundary--")
      .join("\n")
  } else if (r.form) body = urlencoded(r.form)
  return lines.join("\n") + (body !== undefined ? `\n\n${body}` : "")
}
