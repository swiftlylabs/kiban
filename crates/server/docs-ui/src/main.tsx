import { createRoot } from "react-dom/client"
import "./globals.css"
import type { Spec } from "@/lib/openapi"
import type { Protocols } from "@/lib/protocols"
import { DocsProvider } from "@/lib/state"
import { App } from "./App"

async function load<T>(id: string, url: string, optional = false): Promise<T> {
  const inline = document.getElementById(id)
  if (inline?.textContent) return JSON.parse(inline.textContent)
  const res = await fetch(url)
  if (!res.ok) {
    if (optional) return {} as T
    throw new Error(`${url}: ${res.status}`)
  }
  return res.json()
}

const root = createRoot(document.getElementById("root")!)
Promise.all([load<Spec>("minato-spec", "openapi.json"), load<Protocols>("minato-protocols", "docs.json", true)]).then(
  ([spec, protocols]) =>
    root.render(
      <DocsProvider spec={spec} protocols={protocols}>
        <App />
      </DocsProvider>,
    ),
  (err) => root.render(<p style={{ padding: "2rem", fontFamily: "system-ui" }}>Could not load the API description: {String(err)}</p>),
)
