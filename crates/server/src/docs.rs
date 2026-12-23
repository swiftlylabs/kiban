use std::fmt::Write;

use serde_json::Value;

// The page of https://github.com/swiftlylabs/minato, which reads the spec inlined into it.
const SCRIPT: &str = include_str!("../docsui/docs.js");
const STYLE: &str = include_str!("../docsui/docs.css");

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

// `<` only occurs inside JSON strings, where this spelling means the same. Without it a
// `</script>` in a description would end the element.
fn inline_json(value: &Value) -> String {
    value.to_string().replace('<', "\\u003c")
}

pub(crate) fn interactive(spec: &Value, protocols: &Value) -> String {
    let title = escape(spec["info"]["title"].as_str().unwrap_or_default());
    let script = SCRIPT.replace("</script", "<\\/script");
    let style = STYLE.replace("</style", "<\\/style");
    let spec = inline_json(spec);
    let protocols = inline_json(protocols);
    format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>{title} · API Reference</title><script>try{{if((localStorage.getItem("minato-docs-theme")||(matchMedia("(prefers-color-scheme: dark)").matches?"dark":"light"))==="dark")document.documentElement.classList.add("dark")}}catch(e){{}}</script><style>{style}</style></head><body><div id="root"></div><script type="application/json" id="minato-spec">{spec}</script><script type="application/json" id="minato-protocols">{protocols}</script><script>{script}</script></body></html>"#
    )
}

fn type_name(schema: &Value) -> String {
    if let Some(reference) = schema["$ref"].as_str() {
        return reference.rsplit('/').next().unwrap_or_default().to_owned();
    }
    if let Some(options) = schema["anyOf"].as_array() {
        let names: Vec<_> = options.iter().map(type_name).collect();
        return names.join(" | ");
    }
    let name = match &schema["type"] {
        Value::String(name) => name.clone(),
        Value::Array(names) => names
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" | "),
        _ => return "any".to_owned(),
    };
    match name.as_str() {
        "array" => format!("[{}]", type_name(&schema["items"])),
        _ => match schema["format"].as_str() {
            Some(format) => format!("{name} ({format})"),
            None => name,
        },
    }
}

fn entries(value: &Value) -> impl Iterator<Item = (&String, &Value)> {
    value.as_object().into_iter().flatten()
}

fn content(types: &Value) -> String {
    entries(types)
        .map(|(mime, media)| {
            format!(
                "<code>{}</code> {}<br>",
                escape(mime),
                escape(&type_name(&media["schema"]))
            )
        })
        .collect()
}

pub(crate) fn offline(spec: &Value) -> String {
    let text = |value: &Value| escape(value.as_str().unwrap_or_default());
    let title = text(&spec["info"]["title"]);
    let mut page = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title><style>\
         body{{font:15px/1.5 system-ui,sans-serif;max-width:60rem;margin:2rem auto;padding:0 1rem}}\
         section{{border-top:1px solid #ddd}}table{{border-collapse:collapse;width:100%}}\
         th,td{{text-align:left;padding:.25rem .6rem;border-bottom:1px solid #eee}}</style></head>\
         <body><h1>{title} <small>{}</small></h1><p>{}</p>",
        text(&spec["info"]["version"]),
        text(&spec["info"]["description"]),
    );
    for (path, operations) in entries(&spec["paths"]) {
        for (method, operation) in entries(operations) {
            let _ = write!(
                page,
                "<section id=\"{}\"><h2>{} <code>{}</code></h2><p><b>{}</b></p><p>{}</p>",
                text(&operation["operationId"]),
                escape(&method.to_uppercase()),
                escape(path),
                text(&operation["summary"]),
                text(&operation["description"]),
            );
            if let Some(parameters) = operation["parameters"].as_array() {
                page.push_str(
                    "<table><tr><th>Parameter</th><th>In</th><th>Type</th><th>Required</th></tr>",
                );
                for parameter in parameters {
                    let _ = write!(
                        page,
                        "<tr><td><code>{}</code></td><td>{}</td><td>{}</td><td>{}</td></tr>",
                        text(&parameter["name"]),
                        text(&parameter["in"]),
                        escape(&type_name(&parameter["schema"])),
                        if parameter["required"] == true {
                            "yes"
                        } else {
                            ""
                        },
                    );
                }
                page.push_str("</table>");
            }
            if operation["requestBody"].is_object() {
                let _ = write!(
                    page,
                    "<h3>Request body</h3><p>{}</p>",
                    content(&operation["requestBody"]["content"])
                );
            }
            page.push_str("<h3>Responses</h3><table>");
            for (status, response) in entries(&operation["responses"]) {
                let _ = write!(
                    page,
                    "<tr><td><code>{}</code></td><td>{}</td><td>{}</td></tr>",
                    escape(status),
                    text(&response["description"]),
                    content(&response["content"]),
                );
            }
            page.push_str("</table></section>");
        }
    }
    page.push_str("<h2>Schemas</h2>");
    for (name, schema) in entries(&spec["components"]["schemas"]) {
        let _ = write!(
            page,
            "<section id=\"schema-{0}\"><h3>{0}</h3><table><tr><th>Field</th><th>Type</th></tr>",
            escape(name)
        );
        for (field, property) in entries(&schema["properties"]) {
            let _ = write!(
                page,
                "<tr><td><code>{}</code></td><td>{}</td></tr>",
                escape(field),
                escape(&type_name(property))
            );
        }
        page.push_str("</table></section>");
    }
    page.push_str("</body></html>");
    page
}
