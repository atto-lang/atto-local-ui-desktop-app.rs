use crate::index::Units;
use maud::{html, Markup, DOCTYPE};
use serde_json::Value;

pub fn page(content: Markup, q: &str, kind: &str, target: &str) -> Markup {
    html! {
        (DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                meta name="htmx-config" content=r#"{"allowEval":false,"allowScriptTags":false,"includeIndicatorStyles":false,"selfRequestsOnly":true,"historyCacheSize":0,"historyEnabled":false}"#;
                title { "Atto · Local workbench" }
                link rel="stylesheet" href="/assets/style.css";
                script src="/assets/htmx.js" defer {}
            }
            body {
                header { a href="./" class="brand" { "atto" } span { "LOCAL WORKBENCH" } span class="status" { "READ ONLY · LOCAL" } }
                main {
                    aside {
                        h2 { "Workspace" }
                        form action="units" method="get" hx-get="units" hx-target="#results" {
                            label for="q" { "Indexed files" }
                            input id="q" name="q" value=(q) placeholder="Filter by path" maxlength="512";
                            button type="submit" { "Browse files" }
                        }
                        h2 { "Semantic index" }
                        form action="query" method="get" hx-get="query" hx-target="#results" {
                            label for="kind" { "Query" }
                            select id="kind" name="kind" {
                                @for (key, label) in [("symbol","Resolve symbol"),("references","References"),("callers","Callers"),("callees","Callees"),("manifest","Static manifest")] {
                                    option value=(key) selected[key == kind] { (label) }
                                }
                            }
                            label for="target" { "Symbol / qualified key" }
                            input id="target" name="target" value=(target) placeholder="main" maxlength="512";
                            button type="submit" { "Run query" }
                        }
                        p class="muted" { "Compiler facts, not proof of runtime behavior. Refresh the index using the Atto CLI." }
                    }
                    section id="results" aria-live="polite" { (content) }
                }
                footer { "AttoIndex · SQLite · Rust SSR" }
            }
        }
    }
}

pub fn units(data: &Units) -> Markup {
    html! {
        h1 { "Indexed source files" }
        p class="muted" { "SQLite snapshot generation " (data.generation) " · " (data.rows.len()) " rows" }
        @if data.rows.is_empty() { p { "No matching indexed files." } }
        @else {
            table {
                thead { tr { th { "Path" } th { "Outcome" } th { "Compiler version" } } }
                tbody { @for (path, outcome, compiler) in &data.rows {
                    tr { td { (path) } td { (outcome) } td { (compiler) } }
                } }
            }
        }
        @if data.truncated { p { "Showing first 100 matches. Narrow the path filter." } }
    }
}

pub fn evidence(value: &Value) -> Markup {
    let rendered = serde_json::to_string_pretty(value).unwrap_or_else(|_| "Invalid evidence".into());
    html! {
        h1 { "Semantic evidence" }
        p class="muted" { "AttoIndex response, including any supplied uncertainty and coverage gaps." }
        pre { (rendered) }
    }
}

pub fn notice(message: &str) -> Markup {
    html! { h1 { "Unavailable" } p role="alert" { (message) } }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn evidence_is_escaped() {
        let markup = evidence(&serde_json::json!({"x":"<script>bad</script>"})).into_string();
        assert!(markup.contains("&lt;script&gt;"));
        assert!(!markup.contains("<script>"));
    }
}
