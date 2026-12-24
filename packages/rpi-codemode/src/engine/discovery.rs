//! Read-only QuickJS discovery over the invocation's validated public catalog.
use super::*;
const MAX_ANSWER: usize = 64 * 1024;
fn loose(name: &str) -> String {
    let normalized = name.trim().replace(['.', '/'], "__").to_ascii_lowercase();
    normalized
        .strip_prefix("mcp__")
        .unwrap_or(&normalized)
        .to_owned()
}
fn named(namespace: &Value, name: &str) -> bool {
    let key = loose(name);
    namespace["name"]
        .as_str()
        .into_iter()
        .chain(
            namespace["aliases"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str),
        )
        .any(|s| loose(s) == key)
}
fn describe(tool: &Value) -> String {
    let mut text = format!(
        "tools.call({}, {})\n{}",
        tool["name"],
        tool["parameters"],
        tool["description"].as_str().unwrap_or_default()
    );
    if let Some(schema) = tool.get("outputSchema") {
        text.push_str(&format!("\nstructuredContent: {schema}"));
    }
    for rule in tool["promptGuidelines"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        text.push('\n');
        text.push_str(rule);
    }
    bounded(&text, 8192)
}
fn words(text: &str) -> Vec<String> {
    text.split(|ch: char| !ch.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}
fn search(
    catalog: &[Value],
    query: &str,
    options: &Value,
    default: usize,
) -> Result<Vec<Value>, String> {
    if query.len() > 512 {
        return Err("search query too large".into());
    }
    let scope = match options.get("namespace") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_str().ok_or("namespace must be a string")?),
    };
    let limit = integer(options, "limit", default as u64, 1, 32)? as usize;
    let query_words: HashSet<_> = words(query).into_iter().take(32).collect();
    let mut frequency = HashMap::new();
    let mut total = 0usize;
    let mut documents = Vec::new();
    for tool in catalog
        .iter()
        .filter(|t| scope.is_none_or(|s| named(&t["namespace"], s)))
    {
        let mut text = format!(
            "{} {} {}",
            tool["name"], tool["description"], tool["parameters"]
        );
        if scope.is_none() && tool["namespace"].is_object() {
            text.push_str(&tool["namespace"].to_string());
        }
        let terms = words(&text);
        let mut counts = HashMap::new();
        for term in &terms {
            if let Some(key) = query_words.get(term) {
                *counts.entry(key).or_insert(0usize) += 1;
            }
        }
        for key in counts.keys() {
            *frequency.entry(*key).or_insert(0usize) += 1;
        }
        total += terms.len();
        documents.push((tool, terms.len(), counts));
    }
    let n = documents.len() as f64;
    let average = total.max(1) as f64 / n.max(1.0);
    let mut ranked = Vec::new();
    for (tool, length, counts) in documents {
        let name = tool["name"].as_str().unwrap_or_default();
        let exact = name.eq_ignore_ascii_case(query.trim());
        if !exact && counts.is_empty() && !query.trim().is_empty() {
            continue;
        }
        let mut score = 0.0;
        for (term, count) in counts {
            let hits = frequency[term] as f64;
            let idf = ((n + 1.0) / (hits + 0.5)).ln();
            let tf = count as f64;
            score += idf * tf * 2.2 / (tf + 1.2 * (0.25 + 0.75 * length as f64 / average));
        }
        ranked.push((!exact, score, name, tool));
    }
    ranked.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| b.1.total_cmp(&a.1))
            .then_with(|| a.2.cmp(b.2))
    });
    Ok(ranked
        .into_iter()
        .take(limit)
        .map(|(_, _, name, tool)| json!({"name":name,"description":describe(tool)}))
        .collect())
}
impl Bridge {
    fn named_wait(&mut self, name: &str) -> Result<(), String> {
        let wanted = loose(name);
        let mut matching = self.connecting.iter().filter(|entry| {
            let ns = &entry["namespace"];
            named(ns, name)
                || ns["name"]
                    .as_str()
                    .is_some_and(|n| wanted.starts_with(&format!("{}__", loose(n))))
        });
        let Some(entry) = matching.next() else {
            return Ok(());
        };
        if matching.next().is_some() {
            return Err("ambiguous pending namespace".into());
        }
        let canonical = entry["namespace"]["name"]
            .as_str()
            .ok_or("invalid pending namespace")?
            .to_owned();
        self.import_namespace(&canonical, true)
    }
    fn lookup(&mut self, name: &str) -> Result<Option<Value>, String> {
        let catalog: Vec<Value> =
            serde_json::from_str(&self.catalog_json).map_err(|_| "invalid catalog")?;
        let mut groups = catalog
            .iter()
            .filter_map(|t| t.get("namespace"))
            .filter(|ns| named(ns, name));
        let Some(group) = groups.next() else {
            return Ok(None);
        };
        if groups.any(|other| other != group) {
            return Err("ambiguous namespace".into());
        }
        let canonical = group["name"].as_str().ok_or("invalid namespace")?;
        let mut description: Value = serde_json::from_str(&self.describe_namespace(canonical)?)
            .map_err(|_| "invalid namespace")?;
        if description["name"] != canonical {
            return Err("mismatched namespace".into());
        }
        description["tools"] = Value::Array(
            catalog
                .iter()
                .filter(|t| t["namespace"]["name"] == canonical)
                .map(|t| t["name"].clone())
                .collect(),
        );
        Ok(Some(description))
    }
    pub(super) fn discover(&mut self, op: &str, raw: &str) -> Result<String, String> {
        self.check()?;
        if raw.len() > 8192 || self.lookups >= 128 {
            return Err("discovery budget exceeded".into());
        }
        self.lookups += 1;
        let args: Vec<Value> =
            serde_json::from_str(raw).map_err(|_| "invalid discovery arguments")?;
        let first = args.first().unwrap_or(&Value::Null);
        let options = args.get(1).unwrap_or(&Value::Null);
        let mut requests = Vec::new();
        for arg in &args {
            if let Some(items) = arg.as_array() {
                requests.extend(items);
            } else {
                requests.push(arg);
            }
        }
        if requests.len() > 32 {
            return Err("too many discovery arguments".into());
        }
        match op {
            "api" => {
                for arg in &requests {
                    if let Some(name) = arg.as_str().or_else(|| arg["namespace"].as_str()) {
                        self.named_wait(name)?;
                    }
                }
            }
            "searchTools" => {
                if let Some(name) = options["namespace"].as_str() {
                    self.named_wait(name)?;
                }
            }
            "describeNamespace" | "describeTool" => {
                self.named_wait(first.as_str().ok_or("name must be a string")?)?
            }
            _ => return Err("unknown discovery method".into()),
        }
        let catalog: Vec<Value> =
            serde_json::from_str(&self.catalog_json).map_err(|_| "invalid catalog")?;
        let result = match op {
            "searchTools" => Value::Array(search(
                &catalog,
                first.as_str().ok_or("query must be a string")?,
                options,
                8,
            )?),
            "describeTool" => catalog
                .iter()
                .find(|t| t["name"] == *first)
                .map(|t| Value::String(describe(t)))
                .unwrap_or(Value::Null),
            "describeNamespace" => self.lookup(first.as_str().unwrap())?.unwrap_or(Value::Null),
            _ => {
                let mut lines = String::new();
                if requests.is_empty() {
                    for t in &catalog {
                        lines.push_str(t["name"].as_str().unwrap_or_default());
                        lines.push('\n');
                    }
                }
                for arg in requests {
                    self.check()?;
                    let name = arg
                        .as_str()
                        .or_else(|| arg["namespace"].as_str())
                        .unwrap_or_default();
                    if let Some(query) = arg["query"].as_str() {
                        for hit in search(&catalog, query, arg, 6)? {
                            lines.push_str(hit["description"].as_str().unwrap_or_default());
                            lines.push('\n');
                        }
                    } else if let Some(ns) = self.lookup(name)? {
                        lines.push_str(&ns.to_string());
                        lines.push('\n');
                    } else if let Some(tool) = catalog
                        .iter()
                        .find(|t| t["name"].as_str().is_some_and(|n| loose(n) == loose(name)))
                    {
                        lines.push_str(&describe(tool));
                        lines.push('\n');
                    } else {
                        lines.push_str(&format!("No matching tool or namespace: {name}\n"));
                    }
                    if lines.len() >= MAX_ANSWER {
                        break;
                    }
                }
                for pending in &self.connecting {
                    lines.push_str(&format!("{} is connecting\n", pending["namespace"]["name"]));
                }
                Value::String(bounded(&lines, MAX_ANSWER))
            }
        };
        self.check()?;
        let answer = result.to_string();
        if answer.len() > MAX_JSON {
            return Err("discovery response too large".into());
        }
        Ok(answer)
    }
}
