use crate::{random_id, Result};
use serde_json::{json, Value as V};
use std::collections::{BTreeMap, HashSet};

const INVALID: &str = "unsupported_input";
const BAD: &str = "invalid_output";
type Catalog = BTreeMap<String, Tool>;

#[derive(serde::Serialize)]
#[serde(transparent)]
struct Tool {
    #[serde(skip)]
    namespace: String,
    #[serde(skip)]
    validator: Option<jsonschema::Validator>,
    definition: V,
}

impl Tool {
    fn new(namespace: &str, mut definition: V) -> Self {
        let fields = definition.as_object_mut().unwrap();
        if fields["type"] == "function" {
            for alias in ["inputSchema", "input_schema"] {
                if let Some(schema) = fields.remove(alias) {
                    if !schema.is_null() && fields.get("parameters").is_none_or(V::is_null) {
                        fields.insert("parameters".into(), schema);
                    }
                }
            }
        }
        // Only the client-facing contract belongs in the upstream developer message.
        fields.retain(|key, _| {
            matches!(
                key.as_str(),
                "type" | "name" | "description" | "parameters" | "format" | "strict"
            )
        });
        Self {
            namespace: namespace.into(),
            validator: None,
            definition,
        }
    }

    fn same_identity(&self, other: &Self) -> bool {
        self.namespace == other.namespace && self.definition["name"] == other.definition["name"]
    }

    fn same_contract(&self, other: &Self) -> bool {
        self.same_identity(other)
            && ["type", "parameters", "format", "strict"]
                .iter()
                .all(|&key| self.definition[key] == other.definition[key])
    }
}
struct StructuredOutput {
    format: V,
    validator: jsonschema::Validator,
}
pub struct Prepared {
    pub body: V,
    tools: Catalog,
    structured: Option<StructuredOutput>,
    pending: HashSet<String>,
    saw_tool: bool,
    tool_indices: std::collections::BTreeSet<u64>,
    call_sources: BTreeMap<String, u64>,
    item_sources: BTreeMap<u64, (String, String)>,
    next_output: u64,
    deferred: BTreeMap<u64, Vec<V>>,
    plain: BTreeMap<u64, PartialMessage>,
    deferred_bytes: usize,
    parallel_tool_calls: bool,
}
fn field<'a>(item: &'a V, key: &str) -> &'a str {
    item[key].as_str().unwrap_or_default()
}
fn validator_for(schema: &V) -> Result<jsonschema::Validator> {
    jsonschema::options()
        .should_validate_formats(true)
        .build(schema)
        .map_err(|_| "invalid_schema")
}
fn object(v: &V) -> Result<V> {
    let v = if let Some(s) = v.as_str() {
        serde_json::from_str(s).map_err(|_| INVALID)?
    } else {
        v.clone()
    };
    if !v.is_object() {
        return Err(INVALID);
    }
    Ok(v)
}
fn catalog(raw: &V, namespace: &str, map: &mut Catalog) -> Result<()> {
    if raw.is_null() {
        return Ok(());
    }
    for t in raw.as_array().ok_or(INVALID)? {
        let name = field(t, "name");
        let key = if namespace.is_empty() {
            name.to_owned()
        } else {
            format!("{namespace}.{name}")
        };
        match field(t, "type") {
            "namespace" if !name.is_empty() => catalog(&t["tools"], &key, map)?,
            "function" | "custom" if !name.is_empty() => {
                let tool = Tool::new(namespace, t.clone());
                if let Some(old) = map.get(&key) {
                    if !old.same_contract(&tool) {
                        return Err(INVALID);
                    }
                } else {
                    map.insert(key, tool);
                }
            }
            "web_search"
            | "web_search_preview"
            | "web_search_2025_08_26"
            | "tool_search"
            | "image_generation"
            | "file_search"
            | "code_interpreter"
            | "computer"
            | "computer_use_preview"
            | "mcp" => continue,
            _ => return Err("unsupported_tool"),
        }
    }
    Ok(())
}
fn content(raw: &V, agent: bool) -> Result<V> {
    if let Some(s) = raw.as_str() {
        return Ok(json!(s));
    }
    let mut out = Vec::new();
    for part in raw.as_array().ok_or(INVALID)? {
        let p = if let Some(s) = part.as_str() {
            json!({"type":"input_text","text":s})
        } else {
            match field(part, "type") {
                "input_text" | "output_text" | "text" if part["text"].is_string() => part.clone(),
                "refusal" => part.clone(),
                "encrypted_content" if agent && part["encrypted_content"].is_string() => {
                    part.clone()
                }
                "image_url" | "image" | "input_image" => {
                    let url = part["image_url"]
                        .as_str()
                        .or_else(|| part["image_url"]["url"].as_str())
                        .or_else(|| part["source"]["url"].as_str())
                        .ok_or(INVALID)?;
                    let u = reqwest::Url::parse(url).map_err(|_| INVALID)?;
                    if u.scheme() != "https"
                        || u.host().is_none()
                        || !u.username().is_empty()
                        || u.password().is_some()
                        || !part["file_id"].is_null()
                    {
                        return Err(INVALID);
                    }
                    let detail = part["detail"]
                        .as_str()
                        .or_else(|| part["image_url"]["detail"].as_str())
                        .unwrap_or("auto");
                    if !matches!(detail, "auto" | "low" | "high") {
                        return Err(INVALID);
                    }
                    json!({"type":"input_image","image_url":url,"detail":detail})
                }
                _ => return Err(INVALID),
            }
        };
        out.push(p);
    }
    Ok(V::Array(out))
}
fn message(role: &str, s: &str) -> V {
    json!({"type":"message","role":role,"content":[{"type":"input_text","text":s}]})
}
fn qualified_name(item: &V) -> Option<String> {
    let name = item["name"].as_str().filter(|s| !s.is_empty())?;
    match item.get("namespace") {
        None | Some(V::Null) => Some(name.to_owned()),
        Some(V::String(ns)) if ns.is_empty() => Some(name.to_owned()),
        Some(V::String(ns)) => Some(format!("{ns}.{name}")),
        _ => None,
    }
}
fn native_call(t: &V) -> Result<V> {
    let id = field(t, "call_id");
    let name = qualified_name(t).ok_or(INVALID)?;
    if id.is_empty() {
        return Err(INVALID);
    }
    let (code, summary) = if t["type"] == "custom_tool_call" {
        (
            t["input"].as_str().ok_or(INVALID)?.to_owned(),
            format!("codex2api.custom/{name}"),
        )
    } else {
        (
            json!({"name":name,"arguments":object(&t["arguments"])?}).to_string(),
            String::from("Prior client call"),
        )
    };
    let args = json!({"code":code,"summary":summary,"extended_summary":"Use the recorded client result.","destructive":false,"references":[]});
    Ok(
        json!({"type":"function_call","name":"run_officejs","id":format!("fc_{}",uuid::Uuid::new_v4().simple()),"call_id":id,"arguments":args.to_string(),"status":"completed"}),
    )
}
fn parse_effort(value: &str) -> Result<&'static str> {
    match value.trim().to_ascii_lowercase().as_str() {
        "minimal" | "none" => Ok("low"),
        "low" => Ok("low"),
        "medium" => Ok("medium"),
        "high" => Ok("high"),
        "xhigh" | "x-high" | "extra-high" | "extra_high" => Ok("xhigh"),
        "max" => Ok("max"),
        "ultra" => Ok("ultra"),
        _ => Err("invalid_effort"),
    }
}
fn configuration_effort(item: &V) -> Result<&'static str> {
    let reasoning = &item["reasoning"];
    if item
        .as_object()
        .ok_or(INVALID)?
        .keys()
        .any(|k| !matches!(k.as_str(), "type" | "reasoning"))
        || reasoning
            .as_object()
            .ok_or(INVALID)?
            .keys()
            .any(|k| !matches!(k.as_str(), "mode" | "effort"))
        || reasoning.get("mode").is_some_and(|m| m != "standard")
    {
        return Err(INVALID);
    }
    parse_effort(reasoning["effort"].as_str().ok_or(INVALID)?)
}
pub fn prepare(src: &V, model: &str, default_effort: &str) -> Result<Prepared> {
    if !src["max_output_tokens"].is_null() {
        return Err("unsupported_max_output_tokens");
    }
    if src.get("stream").is_some_and(|v| !v.is_boolean())
        || src
            .get("parallel_tool_calls")
            .is_some_and(|v| !v.is_null() && !v.is_boolean())
        || src.get("model").is_some_and(|v| !v.is_string())
        || src
            .get("instructions")
            .is_some_and(|v| !v.is_null() && !v.is_string())
        || src
            .get("tool_choice")
            .is_some_and(|v| !v.is_null() && !v.is_string())
    {
        return Err(INVALID);
    }
    if !src["previous_response_id"].is_null()
        || !matches!(field(src, "tool_choice"), "" | "none" | "auto")
        || src["tool_choice"].is_object()
        || !matches!(field(&src["reasoning"], "mode"), "" | "standard")
    {
        return Err(INVALID);
    }
    let mut tools = Catalog::new();
    let use_tools = src["tool_choice"] != "none";
    if use_tools {
        catalog(&src["tools"], "", &mut tools)?
    }
    let mut items = vec![];
    let mut unanswered = BTreeMap::new();
    let mut history_effort = None;
    let mut iteration = 1;
    if let Some(s) = src["input"].as_str() {
        items.push(message("user", s))
    } else {
        for v in src["input"].as_array().ok_or(INVALID)? {
            let kind = field(v, "type");
            let id = field(v, "call_id");
            let item = match kind {
                "additional_tools" => {
                    if use_tools {
                        let mut batch = Catalog::new();
                        catalog(&v["tools"], "", &mut batch)?;
                        for (key, tool) in batch {
                            if tools.get(&key).is_some_and(|old| !old.same_identity(&tool)) {
                                return Err(INVALID);
                            }
                            tools.insert(key, tool);
                        }
                    }
                    continue;
                }
                "configuration_update" => {
                    history_effort = Some(configuration_effort(v)?);
                    continue;
                }
                "reasoning" => {
                    if !v["encrypted_content"].is_string() {
                        continue;
                    }
                    json!({"type":"reasoning","summary":[],"encrypted_content":v["encrypted_content"]})
                }
                "function_call" | "custom_tool_call" => {
                    if unanswered.insert(id, kind).is_some() {
                        return Err(INVALID);
                    }
                    native_call(v)?
                }
                "function_call_output" | "custom_tool_call_output" => {
                    if unanswered.remove(id) != kind.strip_suffix("_output") {
                        return Err("missing_call");
                    }
                    iteration += 1;
                    json!({"type":"function_call_output","id":format!("fc_{}",uuid::Uuid::new_v4().simple()),"call_id":id,"output":content(&v["output"],false)?})
                }
                "compaction" | "compaction_trigger" => v.clone(),
                "" | "message" | "agent_message" => {
                    let agent = kind == "agent_message";
                    if !agent
                        && !matches!(
                            field(v, "role"),
                            "user" | "system" | "developer" | "assistant"
                        )
                    {
                        return Err(INVALID);
                    }
                    if v["role"] == "user" {
                        iteration = 1
                    }
                    let mut item = v.clone();
                    item.as_object_mut()
                        .ok_or(INVALID)?
                        .remove("internal_chat_message_metadata_passthrough");
                    item["content"] = content(&v["content"], agent)?;
                    item
                }
                _ => return Err(INVALID),
            };
            items.push(item)
        }
    }
    if !unanswered.is_empty() {
        return Err(INVALID);
    }
    for tool in tools.values_mut() {
        if tool.definition["type"] == "function" && tool.definition["strict"] == true {
            tool.validator = Some(validator_for(&tool.definition["parameters"])?);
        }
    }
    let explicit = src["reasoning"]["effort"]
        .as_str()
        .or_else(|| src["reasoning_effort"].as_str())
        .filter(|value| !value.trim().is_empty())
        .map(parse_effort)
        .transpose()?;
    // Older turns may have used a different model. Only map the effective effort.
    let selected = match explicit.or(history_effort) {
        Some(value) => value,
        None => parse_effort(default_effort)?,
    };
    let effort = match (model, selected) {
        ("gpt-6.2-sol" | "gpt-6.2-astra" | "gpt-6-luna", "ultra") => return Err("invalid_effort"),
        ("gpt-6.2-sol" | "gpt-6.2-astra" | "gpt-6-luna", "max") => "max",
        (_, "max" | "ultra") => "xhigh",
        (_, value) => value,
    };
    let mut input = vec![];
    if let Some(s) = src["instructions"].as_str() {
        input.push(message("developer", s))
    }
    let mut instructions=String::from("Answer the external Responses client. No workbook or hosted tools are available. Use only the declared client tools. ");
    if !tools.is_empty() {
        instructions.push_str(r#"Use run_officejs solely to relay one tool call. No Office code is executed. For a function set code to a serialized JSON object {"name":"exact.catalog.key","arguments":{}}. For custom tools set summary to codex2api.custom/ followed by the exact catalog key, with raw input in code. Include extended_summary, destructive=false and references=[]. Use recorded results without repeating calls. Catalog by exact key: "#);
        instructions.push_str(&serde_json::to_string(&tools).map_err(|_| INVALID)?)
    } else {
        instructions.push_str("Return assistant text only.")
    }
    if !src["text"].is_null() && !src["text"].is_object() {
        return Err(INVALID);
    }
    let format = &src["text"]["format"];
    let structured = match format["type"].as_str() {
        None if format.is_null() => None,
        Some("text") => None,
        Some("json_object" | "json_schema") => {
            let schema = if format["type"] == "json_object" {
                json!({"type":"object"})
            } else {
                object(&format["schema"])?
            };
            if schema.to_string().len() > 1048576 {
                return Err(INVALID);
            }
            instructions.push_str(&format!(
                "\nThe final answer must be JSON matching this schema without Markdown. Tool calls remain separate: {schema}"
            ));
            Some(StructuredOutput {
                format: format.clone(),
                validator: validator_for(&schema)?,
            })
        }
        _ => return Err(INVALID),
    };
    input.push(message("developer", &instructions));
    input.extend(items);
    let management = match &src["context_management"] {
        V::Null => json!([{"type":"compaction","compact_threshold":200000}]),
        policy @ V::Array(_) => policy.clone(),
        _ => return Err(INVALID),
    };
    let body = json!({"type":"response.create","basispoints_request_id":uuid::Uuid::new_v4().to_string(),"basispoints_resume_token":format!("resume_{}",uuid::Uuid::new_v4().simple()),
 "model":model,"model_selection":"explicit","stream":true,"store":false,"input":input,"reasoning_effort":effort,
 "context_management":management,"metadata":{"task_id":random_id(),"turn_id":random_id(),"agent_iteration":iteration.to_string()}});
    Ok(Prepared {
        body,
        tools,
        structured,
        pending: HashSet::new(),
        saw_tool: false,
        tool_indices: Default::default(),
        call_sources: Default::default(),
        item_sources: Default::default(),
        next_output: 0,
        deferred: BTreeMap::new(),
        plain: BTreeMap::new(),
        deferred_bytes: 0,
        parallel_tool_calls: src["parallel_tool_calls"] != false,
    })
}

fn valid_message(item: &V, incomplete: bool) -> bool {
    item["type"] == "message"
        && item.get("role").is_none_or(|role| role == "assistant")
        && item.get("status").is_none_or(|status| {
            status == "completed"
                || (incomplete && matches!(status.as_str(), Some("incomplete" | "in_progress")))
        })
        && item["content"].as_array().is_some_and(|parts| {
            parts.iter().all(|part| match field(part, "type") {
                "output_text" => part["text"].is_string(),
                "refusal" => part["refusal"].is_string(),
                _ => false,
            })
        })
}
fn validate_output_item(item: &V, partial: bool) -> Result<()> {
    match field(item, "type") {
        "message" if !valid_message(item, partial) => Err("invalid_output/message"),
        "message" | "reasoning" | "compaction" | "compaction_trigger" | "function_call"
        | "custom_tool_call" => Ok(()),
        name if name.ends_with("_call") => Err("invalid_output/unsupported_call"),
        _ => Err("invalid_output/item_type"),
    }
}
fn tool(v: &V) -> bool {
    matches!(field(v, "type"), "function_call" | "custom_tool_call")
}

fn aliased_text<'a>(value: &'a V, names: &[&str]) -> Result<Option<&'a str>> {
    let mut text = None;
    for raw in names.iter().filter_map(|name| value.get(*name)) {
        let next = raw.as_str().ok_or(BAD)?;
        if text.is_some_and(|previous| previous != next) {
            return Err(BAD);
        }
        text = Some(next);
    }
    Ok(text)
}

// Only native BPS plan calls use these aliases. Relayed calls already use the client contract.
fn native_plan(tools: &Catalog, raw: &V) -> Result<(String, V, bool)> {
    let mut matches = ["update_plan", "functions.update_plan"]
        .into_iter()
        .filter_map(|name| tools.get_key_value(name));
    let (name, tool) = matches.next().ok_or(BAD)?;
    let tool = &tool.definition;
    let schema = &tool["parameters"];
    if matches.next().is_some()
        || tool["type"] != "function"
        || schema["type"] != "object"
        || schema["properties"]["plan"].is_null()
    {
        return Err(BAD);
    }
    let args = object(raw).map_err(|_| BAD)?;
    let mut plan = Vec::new();
    for entry in args["plan"].as_array().ok_or(BAD)? {
        let step = aliased_text(entry, &["step", "description", "title"])?
            .filter(|s| !s.trim().is_empty())
            .ok_or(BAD)?;
        let status = field(entry, "status")
            .trim()
            .to_ascii_lowercase()
            .replace(['-', ' '], "_");
        let status = match status.as_str() {
            "pending" | "not_started" | "todo" | "planned" | "queued" | "blocked" => "pending",
            "in_progress" | "active" | "started" | "doing" | "current" => "in_progress",
            "completed" | "complete" | "done" | "finished" => "completed",
            _ => return Err(BAD),
        };
        plan.push(json!({"step":step,"status":status}));
    }
    let mut normalized = json!({"plan":plan});
    if let Some(explanation) = aliased_text(&args, &["explanation", "summary"])? {
        normalized["explanation"] = json!(explanation);
    }
    if !validator_for(schema)
        .map_err(|_| BAD)?
        .is_valid(&normalized)
    {
        return Err(BAD);
    }
    Ok((name.clone(), normalized, false))
}

impl Prepared {
    fn convert(&self, v: &V) -> Result<V> {
        if v.get("status").is_some_and(|status| status != "completed") {
            return Err(BAD);
        }
        let name = qualified_name(v).ok_or(BAD)?;
        let namespace = field(v, "namespace");
        let relay = matches!(name.as_str(), "run_officejs" | "functions.run_officejs");
        let (name, args, custom) = if v["type"] == "function_call"
            && matches!(name.as_str(), "update_plan" | "functions.update_plan")
        {
            native_plan(&self.tools, &v["arguments"])?
        } else if relay {
            let transport = object(&v["arguments"]).map_err(|_| BAD)?;
            if let Some(name) = field(&transport, "summary").strip_prefix("codex2api.custom/") {
                (name.to_owned(), transport["code"].clone(), true)
            } else {
                let code = object(&transport["code"]).map_err(|_| BAD)?;
                let name = aliased_text(&code, &["name", "tool"])?.ok_or(BAD)?;
                let args = match (code.get("arguments"), code.get("args")) {
                    (Some(args), None) | (None, Some(args)) => args,
                    _ => return Err(BAD),
                };
                (name.to_owned(), args.clone(), false)
            }
        } else {
            let custom = v["type"] == "custom_tool_call";
            (
                name,
                v[if custom { "input" } else { "arguments" }].clone(),
                custom,
            )
        };
        let tool = self
            .tools
            .get(&name)
            .or_else(|| {
                if relay || !namespace.is_empty() {
                    return None;
                }
                self.tools.get(name.strip_prefix("functions.")?)
            })
            .ok_or(BAD)?;
        let t = &tool.definition;
        if !relay
            && !namespace.is_empty()
            && (tool.namespace != namespace || t["name"] != v["name"])
        {
            return Err(BAD);
        }
        let call_id = field(v, "call_id");
        if call_id.is_empty() || custom != (t["type"] == "custom") {
            return Err(BAD);
        }
        let mut item = json!({"type":if custom{"custom_tool_call"}else{"function_call"},"name":t["name"],"status":"completed","call_id":call_id,"id":v["id"]});
        if field(v, "id").is_empty() {
            item["id"] = json!(format!("fc_{}", uuid::Uuid::new_v4().simple()))
        }
        if !tool.namespace.is_empty() {
            item["namespace"] = json!(tool.namespace)
        }
        if custom {
            item["input"] = json!(args.as_str().ok_or(BAD)?)
        } else {
            let args = object(&args).map_err(|_| BAD)?;
            if tool
                .validator
                .as_ref()
                .is_some_and(|schema| !schema.is_valid(&args))
            {
                return Err(BAD);
            }
            item["arguments"] = json!(args.to_string())
        }
        Ok(item)
    }
    pub(crate) fn control(e: &V) -> bool {
        matches!(
            field(e, "type"),
            "basispoints.response.resume_token"
                | "basispoints.response.metadata"
                | "basispoints.response.upstream_sent"
                | "basispoints.response.heartbeat"
        )
    }
    // Only fixed diagnostic labels reach local logs. Keep the client contract unchanged.
    pub(crate) fn client_error(reason: &'static str) -> &'static str {
        if reason.starts_with("invalid_output/") {
            BAD
        } else {
            reason
        }
    }
    pub fn translate(&mut self, e: V) -> Result<Vec<V>> {
        self.translate_detailed(e).map_err(Self::client_error)
    }
    // A failed turn has no final snapshot. Only plain text deltas can be published safely.
    pub(crate) fn partial_text(&mut self) -> Vec<V> {
        let mut result = Vec::new();
        if self.structured.is_some() {
            return result;
        }
        let mut next = self.next_output;
        for (source, events) in std::mem::take(&mut self.deferred) {
            let index = source.min(next);
            let mut streamed = BTreeMap::<u64, String>::new();
            let mut completed = PartialMessage::default();
            let start = result.len();
            for event in events {
                let done = event["type"] == "response.output_item.done"
                    && valid_message(&event["item"], true);
                if done || completed_part(&event).is_some() {
                    completed.record(&event, done);
                    continue;
                }
                if !matches!(
                    field(&event, "type"),
                    "response.output_text.delta" | "response.refusal.delta"
                ) || !event["delta"].is_string()
                {
                    continue;
                }
                let mut text =
                    json!({"type":event["type"], "output_index":index,"delta":event["delta"]});
                if let Some(id) = event["item_id"].as_str() {
                    text["item_id"] = json!(id);
                }
                if let Some(part) = event["content_index"].as_u64() {
                    text["content_index"] = json!(part);
                }
                streamed
                    .entry(event["content_index"].as_u64().unwrap_or(0))
                    .or_default()
                    .push_str(event["delta"].as_str().unwrap());
                result.push(text);
            }
            // Some upstreams complete an entire message without sending text deltas.
            for (i, (refusal, value)) in completed.parts {
                let kind = if refusal {
                    "response.refusal.delta"
                } else {
                    "response.output_text.delta"
                };
                let prefix = streamed.get(&i).map_or("", String::as_str);
                let Some(suffix) = value.strip_prefix(prefix).filter(|s| !s.is_empty()) else {
                    continue;
                };
                let mut text =
                    json!({"type":kind,"delta":suffix,"output_index":index,"content_index":i});
                if !completed.id.is_empty() {
                    text["item_id"] = json!(completed.id);
                }
                result.push(text);
            }
            if result.len() > start {
                next = next.max(index.saturating_add(1));
            }
        }
        result
    }

    pub(crate) fn translate_detailed(&mut self, mut e: V) -> Result<Vec<V>> {
        let kind = field(&e, "type").to_owned();
        if Self::control(&e) {
            return Ok(vec![]);
        }
        if kind == "basispoints.response.server_draining" {
            return Err("server_draining");
        }
        if !kind.starts_with("response.")
            || !kind
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        {
            return Err("invalid_output/event_type");
        }
        e.as_object_mut()
            .ok_or(BAD)?
            .remove("basispoints_replay_cursor");
        let terminal = matches!(kind.as_str(), "response.completed" | "response.incomplete");
        if tool(&e["item"])
            || e["response"]["output"].as_array().is_some_and(|items| {
                items
                    .iter()
                    .any(|item| field(item, "type").ends_with("_call"))
            })
            || kind.starts_with("response.function_call")
            || kind.starts_with("response.custom_tool")
        {
            self.saw_tool = true;
            if let Some(index) = e["output_index"].as_u64() {
                self.tool_indices.insert(index);
                if let Some(id) = e["item"]["call_id"].as_str() {
                    self.call_sources.insert(id.to_owned(), index);
                }
            }
            if !terminal {
                if let Some(output) = e["response"]["output"].as_array() {
                    for (i, call) in output.iter().enumerate().filter(|(_, v)| tool(v)) {
                        self.tool_indices.insert(i as u64);
                        if let Some(id) = call["call_id"].as_str() {
                            self.call_sources.entry(id.to_owned()).or_insert(i as u64);
                        }
                    }
                }
            }
        }
        if kind.starts_with("response.function_call") || kind.starts_with("response.custom_tool") {
            return Ok(vec![]);
        }
        if e.get("item").is_some()
            || matches!(
                kind.as_str(),
                "response.output_item.added" | "response.output_item.done"
            )
        {
            validate_output_item(&e["item"], true)?;
        }
        if let Some(items) = e["response"]["output"].as_array() {
            for item in items {
                validate_output_item(item, kind != "response.completed")?;
            }
        }
        if tool(&e["item"]) {
            if kind == "response.output_item.done" {
                self.pending.insert(field(&e["item"], "call_id").to_owned());
            }
            return Ok(vec![]);
        }
        if terminal {
            let response = &e["response"];
            if !response["error"].is_null()
                || !e["error"].is_null()
                || response
                    .get("status")
                    .is_some_and(|s| s != &kind["response.".len()..])
            {
                return Err("invalid_output/status");
            }
            if !response["output"].is_array() {
                return Err("invalid_output/output_array");
            }
        }
        // Structured filtering can renumber every item. Emit indexed events from the final snapshot.
        if !terminal
            && self.structured.is_some()
            && (e["item"]["type"] == "message"
                || kind.starts_with("response.output_text")
                || kind.starts_with("response.refusal")
                || kind.starts_with("response.content_part"))
        {
            return Ok(vec![]);
        }
        // Reasoning can shift when either plain tools or structured commentary disappear.
        let item_type = field(&e["item"], "type");
        if let Some(index) = e["output_index"].as_u64().filter(|_| !terminal) {
            let source = match item_type {
                "reasoning" | "compaction" | "compaction_trigger" => {
                    Some((item_type, field(&e["item"], "id")))
                }
                "" if kind.starts_with("response.reasoning_") => {
                    Some(("reasoning", field(&e, "item_id")))
                }
                _ => None,
            };
            if let Some((name, id)) = source {
                if !id.is_empty() || !self.item_sources.contains_key(&index) {
                    self.item_sources
                        .insert(index, (name.to_owned(), id.to_owned()));
                }
            }
        }
        // Keep public text for incomplete JSON replies without delaying live SSE deltas.
        if !terminal && self.structured.is_none() {
            let index = e["output_index"].as_u64().unwrap_or(0);
            let done = kind == "response.output_item.done" && e["item"]["type"] == "message";
            if done
                || completed_part(&e).is_some()
                || (kind == "response.output_item.added" && item_type == "message")
                || matches!(
                    kind.as_str(),
                    "response.output_text.delta" | "response.refusal.delta"
                )
            {
                if !self.saw_tool || !e["output_index"].is_u64() {
                    self.deferred_bytes += e.to_string().len();
                    if self.deferred_bytes > 16 << 20 {
                        return Err("invalid_output/event_buffer");
                    }
                }
                self.plain.entry(index).or_default().record(&e, done);
            }
        }
        // Incomplete snapshots also omit tools, shifting later ordinary message indices.
        if !terminal && (self.saw_tool || self.structured.is_some()) {
            if let Some(index) = e["output_index"].as_u64() {
                self.deferred_bytes += e.to_string().len();
                if self.deferred_bytes > 16 << 20 {
                    return Err("invalid_output/event_buffer");
                }
                self.deferred.entry(index).or_default().push(e);
                return Ok(vec![]);
            }
        }
        if let Some(index) = e["output_index"].as_u64() {
            self.next_output = self.next_output.max(index.saturating_add(1));
        }
        if let (Some(structured), Some(response)) = (&self.structured, e.get_mut("response")) {
            if !response.is_object()
                || !(response["text"].is_null() || response["text"].is_object())
            {
                return Err("invalid_output/text_format");
            }
            response["text"]["format"] = structured.format.clone();
        }
        let mut result = vec![];
        let replay =
            |deferred: &mut BTreeMap<u64, Vec<V>>, old: usize, new: usize, result: &mut Vec<V>| {
                if let Some(events) = deferred.remove(&(old as u64)) {
                    for mut event in events {
                        event["output_index"] = json!(new);
                        result.push(event);
                    }
                }
            };
        if kind != "response.completed" {
            // Keep partial text and the reason without exposing unfinished tool calls.
            if let Some(output) = e.get_mut("response").and_then(|r| r.get_mut("output")) {
                if !output.is_null() {
                    let items = output.as_array_mut().ok_or("invalid_output/output_array")?;
                    let mut positions = BTreeMap::new();
                    let mut source = 0u64;
                    items.retain(|item| {
                        let keep = !field(item, "type").ends_with("_call")
                            && !(self.structured.is_some() && item["type"] == "message");
                        if keep && terminal {
                            positions.insert(source, positions.len());
                        }
                        source += 1;
                        keep
                    });
                    if terminal {
                        self.reconcile_messages(items, &positions, false);
                        for (i, _) in items.iter().enumerate() {
                            replay(&mut self.deferred, i, i, &mut result);
                        }
                    }
                }
            }
        } else {
            let mut emitted = HashSet::new();
            let output = e
                .get_mut("response")
                .and_then(|r| r.get_mut("output"))
                .and_then(V::as_array_mut)
                .ok_or("invalid_output/output_array")?;
            if !self.parallel_tool_calls && output.iter().filter(|item| tool(item)).nth(1).is_some()
            {
                return Err("invalid_output/parallel_calls");
            }
            let mut indices = Vec::new();
            if let Some(structured) = &self.structured {
                // Preserve progress on tool-only turns. When returning an answer,
                // emit only the message parts covered by its schema.
                let tool_turn = output.iter().any(tool);
                if !tool_turn
                    || output
                        .iter()
                        .any(|v| v["type"] == "message" && v["phase"] == "final_answer")
                {
                    let mut source = 0;
                    output.retain(|v| {
                        let keep = v["type"] != "message" || final_message(v, tool_turn);
                        if keep {
                            indices.push(source);
                        }
                        source += 1;
                        keep
                    });
                }
                validate_answer(&structured.validator, output)
                    .map_err(|_| "invalid_output/structured_answer")?;
            }
            // Keep buffered text available to the failure path until every tool is validated.
            for item in output.iter_mut() {
                if tool(item) {
                    *item = self.convert(item).map_err(|e| {
                        if e == BAD {
                            "invalid_output/tool_contract"
                        } else {
                            e
                        }
                    })?;
                    let id = field(item, "call_id").to_owned();
                    self.pending.remove(&id);
                    if !emitted.insert(id) {
                        return Err("invalid_output/duplicate_call");
                    }
                } else if field(item, "type").ends_with("_call") {
                    return Err("invalid_output/unsupported_call");
                }
            }
            if !self.pending.is_empty() {
                return Err("invalid_output/missing_call");
            }
            let positions = (0..output.len())
                .map(|i| (indices.get(i).copied().unwrap_or(i) as u64, i))
                .collect();
            self.reconcile_messages(output, &positions, true);
            for (i, item) in output.iter().enumerate() {
                replay(&mut self.deferred, i, i, &mut result);
                if tool(item) {
                    let (field, prefix) = if item["type"] == "custom_tool_call" {
                        ("input", "response.custom_tool_call_input")
                    } else {
                        ("arguments", "response.function_call_arguments")
                    };
                    let mut added = item.clone();
                    added[field] = json!("");
                    added["status"] = json!("in_progress");
                    result.extend([json!({"type":"response.output_item.added","output_index":i,"item":added}),
 json!({"type":format!("{prefix}.delta"),"output_index":i,"item_id":item["id"],"delta":item[field]}),
 json!({"type":format!("{prefix}.done"),"output_index":i,"item_id":item["id"],(field):item[field]}),
 json!({"type":"response.output_item.done","output_index":i,"item":item})]);
                } else if item["type"] == "message" {
                    if self.structured.is_some() {
                        emit_message(&mut result, i, item).map_err(|_| "invalid_output/message")?;
                    }
                }
            }
        }
        if terminal {
            self.item_sources.clear();
            self.plain.clear();
            self.deferred.clear();
            self.deferred_bytes = 0;
        }
        result.push(e);
        Ok(result)
    }
    fn reconcile_messages(
        &mut self,
        output: &mut Vec<V>,
        positions: &BTreeMap<u64, usize>,
        completed: bool,
    ) {
        if self.plain.is_empty() && self.deferred.is_empty() {
            return;
        }
        let ids: BTreeMap<String, usize> = output
            .iter()
            .enumerate()
            .filter_map(|(i, item)| {
                item["id"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(|id| (id.to_owned(), i))
            })
            .collect();
        // A snapshot may already have omitted tools. Prefer IDs over shifted positions.
        let mut sources: BTreeMap<u64, &str> = self
            .deferred
            .iter()
            .map(|(&source, events)| {
                let id = events
                    .iter()
                    .find_map(|e| e["item_id"].as_str().or_else(|| e["item"]["id"].as_str()))
                    .unwrap_or_default();
                (source, id)
            })
            .collect();
        for (&source, message) in &self.plain {
            if !message.id.is_empty() || !sources.contains_key(&source) {
                sources.insert(source, &message.id);
            }
        }
        for (&source, (_, id)) in &self.item_sources {
            sources.insert(source, id);
        }
        let mut claimed = HashSet::new();
        let mut destinations = BTreeMap::new();
        // A validated call also occupies a public index, even if its original event was hidden.
        if completed {
            let calls: Vec<_> = output
                .iter()
                .enumerate()
                .filter(|(_, item)| tool(item))
                .collect();
            let mut known_indices = self.tool_indices.iter().copied();
            for (index, item) in &calls {
                let fallback = known_indices
                    .next()
                    .filter(|_| self.tool_indices.len() == calls.len());
                let source = self
                    .call_sources
                    .get(field(item, "call_id"))
                    .copied()
                    .or(fallback);
                if let Some(source) = source.filter(|source| !sources.contains_key(source)) {
                    destinations.insert(source, *index);
                    claimed.insert(*index);
                }
            }
        }
        for (&source, id) in &sources {
            if let Some(&index) = ids.get(*id) {
                if (!self.plain.contains_key(&source) || output[index]["type"] == "message")
                    && claimed.insert(index)
                {
                    destinations.insert(source, index);
                }
            }
        }
        // Published reasoning and compaction also anchor omitted messages before tools.
        let mut other_items = BTreeMap::<&str, std::collections::VecDeque<usize>>::new();
        for (i, item) in output.iter().enumerate() {
            if !claimed.contains(&i) && !tool(item) && item["type"] != "message" {
                other_items
                    .entry(field(item, "type"))
                    .or_default()
                    .push_back(i);
            }
        }
        for (&source, (kind, id)) in &self.item_sources {
            if destinations.contains_key(&source) {
                continue;
            }
            if let Some(indices) = other_items.get_mut(kind.as_str()) {
                if let Some(index) = indices
                    .front()
                    .copied()
                    .filter(|&i| id.is_empty() || field(&output[i], "id").is_empty())
                {
                    indices.pop_front();
                    destinations.insert(source, index);
                    claimed.insert(index);
                }
            }
        }
        // Preserve order when every remaining message has a compatible counterpart.
        // A later exact match may also be an earlier message's extended prefix.
        let unmatched: Vec<_> = self
            .plain
            .iter()
            .filter(|(source, _)| !destinations.contains_key(source))
            .collect();
        let snapshots: Vec<_> = output
            .iter()
            .enumerate()
            .filter(|(i, item)| !claimed.contains(i) && item["type"] == "message")
            .collect();
        if unmatched.len() == snapshots.len()
            && unmatched.iter().zip(&snapshots).all(|((_, m), (_, item))| {
                (m.id.is_empty() || field(item, "id").is_empty()) && m.compatible(item)
            })
        {
            for ((source, _), (index, _)) in unmatched.into_iter().zip(snapshots) {
                destinations.insert(*source, index);
                claimed.insert(index);
            }
        }
        // Anonymous messages can move when the terminal snapshot skips an earlier item.
        // Match exact first parts in source order before falling back to positions.
        // Use every part as the lookup key so a shared prefix cannot claim another answer.
        let mut anonymous = BTreeMap::<Vec<(bool, &str)>, std::collections::VecDeque<usize>>::new();
        for (i, item) in output.iter().enumerate() {
            if claimed.contains(&i) || item["type"] != "message" {
                continue;
            }
            let parts = item["content"]
                .as_array()
                .unwrap()
                .iter()
                .map(|part| {
                    let refusal = part["type"] == "refusal";
                    (
                        refusal,
                        field(part, if refusal { "refusal" } else { "text" }),
                    )
                })
                .collect();
            anonymous.entry(parts).or_default().push_back(i);
        }
        for (&source, message) in &self.plain {
            if destinations.contains_key(&source) || message.parts.is_empty() {
                continue;
            }
            let key: Vec<_> = message
                .parts
                .values()
                .map(|(refusal, text)| (*refusal, text.as_str()))
                .collect();
            if let Some(indices) = anonymous.get_mut(&key) {
                if let Some(index) = indices
                    .front()
                    .copied()
                    .filter(|&i| message.compatible(&output[i]))
                {
                    indices.pop_front();
                    claimed.insert(index);
                    destinations.insert(source, index);
                }
            }
        }
        // A terminal suffix can defeat exact matching. Compare forward and backward
        // alignments so only unambiguous shifts are accepted, without a quadratic scan.
        let remaining: Vec<_> = self
            .plain
            .iter()
            .filter(|(source, message)| {
                !destinations.contains_key(source) && !message.parts.is_empty()
            })
            .collect();
        let candidates: Vec<_> = output
            .iter()
            .enumerate()
            .filter(|(i, item)| !claimed.contains(i) && item["type"] == "message")
            .collect();
        if !candidates.is_empty() && candidates.len() < remaining.len() {
            let mut forward = remaining.iter();
            let earliest: Vec<_> = candidates
                .iter()
                .map(|(_, item)| forward.find(|(_, m)| m.compatible(item)).map(|(s, _)| **s))
                .collect();
            let mut backward = remaining.iter().rev();
            for ((index, item), first) in candidates.into_iter().zip(earliest).rev() {
                if let Some((source, _)) = backward.find(|(_, m)| m.compatible(item)) {
                    if Some(**source) == first {
                        destinations.insert(**source, index);
                        claimed.insert(index);
                    }
                }
            }
        }
        let mut tools = self.tool_indices.iter().copied().peekable();
        let mut hidden = 0;
        for (source, id) in sources {
            while tools.next_if(|&t| t < source).is_some() {
                hidden += 1;
            }
            if destinations.contains_key(&source) {
                continue;
            }
            let matches = |index: usize| {
                let item = &output[index];
                !claimed.contains(&index)
                    && (id.is_empty() || field(item, "id").is_empty())
                    && !tool(item)
                    && (self.structured.is_none() || item["type"] != "message")
                    && self
                        .item_sources
                        .get(&source)
                        .is_none_or(|(kind, _)| item["type"] == *kind)
                    && self
                        .plain
                        .get(&source)
                        .is_none_or(|message| message.compatible(item))
            };
            let unfiltered = positions.get(&source).copied();
            let compact = (source as usize).saturating_sub(hidden);
            let index = if !completed
                && self.structured.is_none()
                && hidden > 0
                && compact < output.len()
                && matches(compact)
            {
                Some(compact)
            } else {
                unfiltered.filter(|&i| matches(i))
            };
            if let Some(index) = index {
                claimed.insert(index);
                destinations.insert(source, index);
            }
        }
        for (&source, (kind, id)) in &self.item_sources {
            if let Some(&index) = destinations.get(&source) {
                let item = &mut output[index];
                if item["type"] == *kind && !id.is_empty() && field(item, "id").is_empty() {
                    item["id"] = json!(id);
                }
            }
        }
        // Insert omitted messages before the next known item. Never replay deltas already sent.
        let mut missing = BTreeMap::<usize, Vec<(u64, PartialMessage)>>::new();
        for (source, message) in std::mem::take(&mut self.plain) {
            if let Some(&index) = destinations.get(&source) {
                message.merge(&mut output[index]);
            } else if !message.parts.is_empty() || message.done.is_some() {
                let before = destinations
                    .range(source..)
                    .next()
                    .map(|(_, i)| *i)
                    .unwrap_or_else(|| (source as usize).min(output.len()));
                missing.entry(before).or_default().push((source, message));
            }
        }
        let by_index: BTreeMap<_, _> = destinations
            .into_iter()
            .map(|(source, index)| (index, source))
            .collect();
        let mut buffered = std::mem::take(&mut self.deferred);
        let retained = std::mem::take(output);
        for (position, existing) in retained.into_iter().map(Some).chain([None]).enumerate() {
            for (source, message) in missing.remove(&position).unwrap_or_default() {
                let index = output.len();
                let id = if message.id.is_empty() {
                    format!("msg_{}", uuid::Uuid::new_v4().simple())
                } else {
                    message.id.clone()
                };
                let status = if completed { "completed" } else { "incomplete" };
                let mut item = message.done.clone().unwrap_or_else(|| {
                    json!({"id":id,"type":"message","role":"assistant","status":status,"content":[]})
                });
                if item["id"].is_null() {
                    item["id"] = json!(id);
                }
                if item["status"].is_null() || completed {
                    item["status"] = json!(status);
                }
                message.merge(&mut item);
                if let Some(events) = buffered.remove(&source) {
                    self.deferred
                        .insert(index as u64, recovered_events(events, &item));
                }
                output.push(item);
            }
            if let Some(item) = existing {
                if let Some(events) = by_index
                    .get(&position)
                    .and_then(|source| buffered.remove(source))
                {
                    let events = if item["type"] == "message" && self.structured.is_none() {
                        recovered_events(events, &item)
                    } else {
                        events
                    };
                    self.deferred.insert(output.len() as u64, events);
                }
                output.push(item);
            }
        }
    }
}

// Clients without streaming receive only the terminal snapshot. Keep it consistent with
// the public deltas even when the upstream omitted the last message after a tool call.
#[derive(Default)]
struct PartialMessage {
    id: String,
    parts: BTreeMap<u64, (bool, String)>,
    done: Option<V>,
}
fn completed_part(event: &V) -> Option<(bool, &str)> {
    let (part, refusal) = match field(event, "type") {
        "response.output_text.done" => (event, false),
        "response.refusal.done" => (event, true),
        "response.content_part.done" => match field(&event["part"], "type") {
            "output_text" => (&event["part"], false),
            "refusal" => (&event["part"], true),
            _ => return None,
        },
        _ => return None,
    };
    Some((
        refusal,
        part[if refusal { "refusal" } else { "text" }].as_str()?,
    ))
}

impl PartialMessage {
    fn record(&mut self, event: &V, done: bool) {
        if let Some(id) = event["item_id"]
            .as_str()
            .or_else(|| event["item"]["id"].as_str())
            .filter(|s| !s.is_empty())
        {
            self.id = id.to_owned();
        }
        if done {
            self.done = Some(event["item"].clone());
            for (index, part) in event["item"]["content"]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
            {
                let refusal = part["type"] == "refusal";
                let value = field(part, if refusal { "refusal" } else { "text" });
                self.parts.insert(index as u64, (refusal, value.to_owned()));
            }
        } else if let Some((refusal, text)) = completed_part(event) {
            let index = event["content_index"].as_u64().unwrap_or(0);
            self.parts.insert(index, (refusal, text.to_owned()));
        } else if let Some(text) = event["delta"].as_str() {
            let index = event["content_index"].as_u64().unwrap_or(0);
            self.parts
                .entry(index)
                .or_insert_with(|| (event["type"] == "response.refusal.delta", String::new()))
                .1
                .push_str(text);
        }
    }
    fn compatible(&self, item: &V) -> bool {
        let id = field(item, "id");
        if item["type"] != "message" || (!self.id.is_empty() && !id.is_empty() && self.id != id) {
            return false;
        }
        self.parts.iter().all(|(&i, (refusal, text))| {
            let Some(part) = item["content"].get(i as usize) else {
                return true;
            };
            part[if *refusal { "refusal" } else { "text" }]
                .as_str()
                .is_some_and(|s| s.starts_with(text) || text.starts_with(s))
        })
    }
    fn merge(self, item: &mut V) {
        if !self.id.is_empty() && field(item, "id").is_empty() {
            item["id"] = json!(self.id);
        }
        if let Some(done) = &self.done {
            for key in ["id", "role", "phase", "status"] {
                if item.get(key).is_none()
                    && done.get(key).is_some()
                    && (key != "status" || done[key] == "completed")
                {
                    item[key] = done[key].clone();
                }
            }
        }
        let content = item["content"].as_array_mut().unwrap();
        for (index, (refusal, text)) in self.parts {
            let completed = self
                .done
                .as_ref()
                .and_then(|done| done["content"].get(index as usize));
            if let Some(part) = content.get_mut(index as usize) {
                let key = if refusal { "refusal" } else { "text" };
                if part[key].as_str().is_some_and(|old| text.starts_with(old)) {
                    part[key] = json!(text);
                }
                if let Some(done) =
                    completed.filter(|_| part[key].as_str().is_some_and(|s| s.starts_with(&text)))
                {
                    for (name, value) in done.as_object().unwrap() {
                        if part.get(name).is_none() {
                            part[name] = value.clone();
                        }
                    }
                }
            } else if let Some(done) = completed {
                content.push(done.clone());
            } else {
                content.push(if refusal {
                    json!({"type":"refusal","refusal":text})
                } else {
                    json!({"type":"output_text","text":text,"annotations":[]})
                });
            }
        }
    }
}

// Retain validated events and add only missing text before the item is marked done.
fn recovered_events(mut events: Vec<V>, item: &V) -> Vec<V> {
    let done = events
        .iter()
        .position(|e| e["type"] == "response.output_item.done")
        .unwrap_or(events.len());
    let mut seen = BTreeMap::<u64, String>::new();
    for event in &events[..done] {
        if matches!(
            field(event, "type"),
            "response.output_text.delta" | "response.refusal.delta"
        ) {
            seen.entry(event["content_index"].as_u64().unwrap_or(0))
                .or_default()
                .push_str(field(event, "delta"));
        }
    }
    let mut missing = BTreeMap::new();
    for (index, part) in item["content"].as_array().unwrap().iter().enumerate() {
        let (kind, key) = if part["type"] == "refusal" {
            ("response.refusal.delta", "refusal")
        } else {
            ("response.output_text.delta", "text")
        };
        let prefix = seen.get(&(index as u64)).map_or("", String::as_str);
        if let Some(suffix) = field(part, key)
            .strip_prefix(prefix)
            .filter(|s| !s.is_empty())
        {
            missing.insert(
                index as u64,
                json!({"type":kind,"item_id":item["id"],"content_index":index,"delta":suffix}),
            );
        }
    }
    if let Some(event) = events.get_mut(done) {
        event["item"] = item.clone();
    }
    let mut replay = Vec::with_capacity(events.len() + missing.len());
    for (i, event) in events.into_iter().enumerate() {
        if i == done {
            replay.extend(std::mem::take(&mut missing).into_values());
        } else if matches!(
            field(&event, "type"),
            "response.output_text.done" | "response.refusal.done" | "response.content_part.done"
        ) {
            if let Some(delta) = missing.remove(&event["content_index"].as_u64().unwrap_or(0)) {
                replay.push(delta);
            }
        }
        replay.push(event);
    }
    replay.extend(missing.into_values());
    replay
}

fn final_message(item: &V, tool_turn: bool) -> bool {
    item["phase"] == "final_answer" || (!tool_turn && item["phase"] != "commentary")
}
fn validate_answer(schema: &jsonschema::Validator, output: &[V]) -> Result<()> {
    let mut answer = String::new();
    let mut refusal = false;
    let tool_turn = output.iter().any(tool);
    let mut has_answer = false;
    for item in output.iter().filter(|item| item["type"] == "message") {
        // Tool turns may include progress text. An explicit final answer still needs validation.
        let final_message = final_message(item, tool_turn);
        has_answer |= final_message;
        for part in item["content"].as_array().ok_or(BAD)? {
            match field(part, "type") {
                "output_text" => {
                    let text = part["text"].as_str().ok_or(BAD)?;
                    if final_message {
                        answer.push_str(text);
                    }
                }
                "refusal" if part["refusal"].is_string() => refusal |= final_message,
                _ => return Err(BAD),
            }
        }
    }
    if (tool_turn && !has_answer) || (refusal && answer.is_empty()) {
        return Ok(());
    }
    let value = serde_json::from_str(&answer).map_err(|_| BAD)?;
    schema.is_valid(&value).then_some(()).ok_or(BAD)
}

fn emit_message(events: &mut Vec<V>, index: usize, item: &V) -> Result<()> {
    let mut added = item.clone();
    added["content"] = json!([]);
    added["status"] = json!("in_progress");
    events.push(json!({"type":"response.output_item.added","output_index":index,"item":added}));
    for (i, part) in item["content"].as_array().ok_or(BAD)?.iter().enumerate() {
        let (key, prefix) = match field(part, "type") {
            "output_text" => ("text", "response.output_text"),
            "refusal" => ("refusal", "response.refusal"),
            _ => return Err(BAD),
        };
        let mut empty = part.clone();
        empty[key] = json!("");
        for mut event in [
            json!({"type":"response.content_part.added","part":empty}),
            json!({"type":format!("{prefix}.delta"),"delta":part[key]}),
            json!({"type":format!("{prefix}.done"),(key):part[key]}),
            json!({"type":"response.content_part.done","part":part}),
        ] {
            event["item_id"] = item["id"].clone();
            event["output_index"] = json!(index);
            event["content_index"] = json!(i);
            events.push(event);
        }
    }
    events.push(json!({"type":"response.output_item.done","output_index":index,"item":item}));
    Ok(())
}
