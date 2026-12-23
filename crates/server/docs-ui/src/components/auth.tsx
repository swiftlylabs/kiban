import { type Op, type Requirement, requirements } from "@/lib/openapi"
import { schemeKind } from "@/lib/request"
import { useDocs } from "@/lib/state"
import { Input } from "@/components/ui/input"
import { Field } from "@/components/console"

export function AuthFields({ op, security }: { op?: Op; security?: Requirement[] }) {
  const { spec, creds, setCred } = useDocs()
  const all = spec.components?.securitySchemes ?? {}
  const reqs = op ? requirements(spec, op) : security
  const names = reqs ? [...new Set(reqs.flatMap((r) => Object.keys(r)))] : Object.keys(all)
  const schemes = names.filter((n) => all[n])
  if (!schemes.length) return null
  return (
    <div className="space-y-2.5">
      <h4 className="text-xs font-semibold tracking-wide text-muted-foreground uppercase">Authentication</h4>
      {schemes.map((name) => {
        const s = all[name]
        const kind = schemeKind(s)
        const c = creds[name] ?? {}
        const where = kind === "apiKey" ? `${s.in ?? "header"} ${s.name ?? name}` : kind === "basic" ? "HTTP basic" : "bearer token"
        return kind === "basic" ? (
          <div key={name} className="grid grid-cols-2 gap-2">
            <Field name={`${name} · username`} hint={where}>
              <Input value={c.user ?? ""} onChange={(e) => setCred(name, "user", e.target.value)} className="h-8 text-xs" autoComplete="off" />
            </Field>
            <Field name="password">
              <Input type="password" value={c.pass ?? ""} onChange={(e) => setCred(name, "pass", e.target.value)} className="h-8 text-xs" autoComplete="off" />
            </Field>
          </div>
        ) : (
          <Field key={name} name={name} hint={where}>
            <Input
              type="password"
              placeholder={kind === "apiKey" ? "API key" : "Token"}
              value={c.token ?? ""}
              onChange={(e) => setCred(name, "token", e.target.value)}
              className="h-8 font-mono text-xs"
              autoComplete="off"
            />
          </Field>
        )
      })}
      <p className="text-xs text-muted-foreground">Kept in this tab only, and used by the code samples and test requests.</p>
    </div>
  )
}
