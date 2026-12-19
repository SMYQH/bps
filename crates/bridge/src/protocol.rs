use crate::{random_id, Result};
use serde_json::{json, Value as V};
use std::collections::{BTreeMap, HashSet};

const INVALID: &str = "unsupported_input";
const BAD: &str = "invalid_output";
type Catalog = BTreeMap<String, V>;
pub struct Prepared {
    pub body: V,
    tools: Catalog,
    validator: Option<jsonschema::Validator>,
    pending: HashSet<String>,
}
fn field<'a>(item: &'a V, key: &str) -> &'a str {
    item[key].as_str().unwrap_or_default()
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
fn catalog(raw: &V, prefix: &str, map: &mut Catalog) -> Result<()> {
    if raw.is_null() {
        return Ok(());
    }
    for t in raw.as_array().ok_or(INVALID)? {
        let name = field(t, "name");
        let key = format!("{prefix}{name}");
        match field(t, "type") {
            "namespace" if !name.is_empty() => catalog(&t["tools"], &format!("{key}."), map)?,
            "function" | "custom" if !name.is_empty() => {
                if map.insert(key, t.clone()).is_some_and(|old| old != *t) {
                    return Err(INVALID);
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
fn native_call(t: &V) -> Result<V> {
    let id = field(t, "call_id");
    let mut name = field(t, "name").to_owned();
    if id.is_empty() || name.is_empty() {
        return Err(INVALID);
    }
    if let Some(ns) = t["namespace"].as_str().filter(|s| !s.is_empty()) {
        name = format!("{ns}.{name}")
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
pub fn prepare(src: &V, model: &str, default_effort: &str) -> Result<Prepared> {
    if src.get("stream").is_some_and(|v| !v.is_boolean())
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
    let mut seen = HashSet::new();
    let mut history_effort = default_effort;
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
                        tools.extend(batch)
                    }
                    continue;
                }
                "configuration_update" => {
                    history_effort = v["reasoning"]["effort"].as_str().ok_or(INVALID)?;
                    continue;
                }
                "reasoning" => {
                    if !v["encrypted_content"].is_string() {
                        continue;
                    }
                    json!({"type":"reasoning","summary":[],"encrypted_content":v["encrypted_content"]})
                }
                "function_call" | "custom_tool_call" => {
                    if !seen.insert(id) {
                        return Err(INVALID);
                    }
                    native_call(v)?
                }
                "function_call_output" | "custom_tool_call_output" => {
                    if !seen.remove(id) {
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
    let explicit = src["reasoning"]["effort"]
        .as_str()
        .or_else(|| src["reasoning_effort"].as_str())
        .unwrap_or(history_effort);
    let effort = match explicit {
        "minimal" | "none" => "low",
        "x-high" | "extra-high" | "extra_high" => "xhigh",
        "low" | "medium" | "high" | "xhigh" => explicit,
        "max" if matches!(model, "gpt-6.2-sol" | "gpt-6.2-astra") => "max",
        "max" | "ultra" if !matches!(model, "gpt-6.2-sol" | "gpt-6.2-astra") => "xhigh",
        _ => return Err("invalid_effort"),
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
    let format = &src["text"]["format"];
    let validator = match field(format, "type") {
        "" | "text" => None,
        "json_object" | "json_schema" => {
            let schema = if format["type"] == "json_object" {
                json!({"type":"object"})
            } else {
                object(&format["schema"])?
            };
            if schema.to_string().len() > 1048576 {
                return Err(INVALID);
            }
            instructions.push_str(&format!(
                "\nReturn only JSON matching this schema without Markdown: {schema}"
            ));
            Some(jsonschema::validator_for(&schema).map_err(|_| "invalid_schema")?)
        }
        _ => return Err(INVALID),
    };
    input.push(message("developer", &instructions));
    input.extend(items);
    let body = json!({"type":"response.create","basispoints_request_id":uuid::Uuid::new_v4().to_string(),"basispoints_resume_token":format!("resume_{}",uuid::Uuid::new_v4().simple()),
 "model":model,"model_selection":"explicit","stream":true,"store":false,"input":input,"reasoning_effort":effort,
 "context_management":[{"type":"compaction","compact_threshold":200000}],"metadata":{"task_id":random_id(),"turn_id":random_id(),"agent_iteration":iteration.to_string()}});
    Ok(Prepared {
        body,
        tools,
        validator,
        pending: HashSet::new(),
    })
}

fn tool(v: &V) -> bool {
    matches!(field(v, "type"), "function_call" | "custom_tool_call")
}
impl Prepared {
    fn convert(&self, v: &V) -> Result<V> {
        let (name, args, custom) =
            if matches!(field(v, "name"), "run_officejs" | "functions.run_officejs") {
                let transport = object(&v["arguments"])?;
                if let Some(name) = field(&transport, "summary").strip_prefix("codex2api.custom/") {
                    (name.to_owned(), transport["code"].clone(), true)
                } else {
                    let code = object(&transport["code"])?;
                    (
                        field(&code, "name").to_owned(),
                        code["arguments"].clone(),
                        false,
                    )
                }
            } else {
                let custom = v["type"] == "custom_tool_call";
                (
                    field(v, "name").to_owned(),
                    v[if custom { "input" } else { "arguments" }].clone(),
                    custom,
                )
            };
        let t = self
            .tools
            .get(&name)
            .or_else(|| self.tools.get(name.strip_prefix("functions.")?))
            .ok_or(BAD)?;
        let call_id = field(v, "call_id");
        if call_id.is_empty() || custom != (t["type"] == "custom") {
            return Err(BAD);
        }
        let mut item = json!({"type":if custom{"custom_tool_call"}else{"function_call"},"name":t["name"],"status":"completed","call_id":call_id,"id":v["id"]});
        if field(v, "id").is_empty() {
            item["id"] = json!(format!("fc_{}", uuid::Uuid::new_v4().simple()))
        }
        if let Some((ns, _)) = name.rsplit_once('.') {
            if self.tools.contains_key(&name) && t["name"] != name {
                item["namespace"] = json!(ns)
            }
        }
        if custom {
            item["input"] = json!(args.as_str().ok_or(BAD)?)
        } else {
            item["arguments"] = json!(object(&args)?.to_string())
        }
        Ok(item)
    }
    pub fn translate(&mut self, mut e: V) -> Result<Vec<V>> {
        let kind = field(&e, "type").to_owned();
        if matches!(
            kind.as_str(),
            "basispoints.response.resume_token"
                | "basispoints.response.metadata"
                | "basispoints.response.upstream_sent"
                | "basispoints.response.heartbeat"
        ) {
            return Ok(vec![]);
        }
        if !kind.starts_with("response.")
            || !kind
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        {
            return Err(BAD);
        }
        e.as_object_mut()
            .ok_or(BAD)?
            .remove("basispoints_replay_cursor");
        if kind.starts_with("response.function_call") || kind.starts_with("response.custom_tool") {
            return Ok(vec![]);
        }
        if field(&e["item"], "type").ends_with("_call") && !tool(&e["item"]) {
            return Err(BAD);
        }
        if tool(&e["item"]) {
            if kind == "response.output_item.done" {
                self.pending.insert(field(&e["item"], "call_id").to_owned());
            }
            return Ok(vec![]);
        }
        if self.validator.is_some()
            && (e["item"]["type"] == "message"
                || kind.starts_with("response.output_text")
                || kind.starts_with("response.content_part"))
        {
            return Ok(vec![]);
        }
        let mut result = vec![];
        if kind == "response.completed" {
            let mut emitted = HashSet::new();
            let mut message = false;
            let output = e["response"]["output"].as_array_mut().ok_or(BAD)?;
            for (i, item) in output.iter_mut().enumerate() {
                if tool(item) {
                    *item = self.convert(item)?;
                    let id = field(item, "call_id").to_owned();
                    self.pending.remove(&id);
                    if !emitted.insert(id) {
                        return Err(BAD);
                    }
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
                    if let Some(schema) = &self.validator {
                        let text: String = item["content"]
                            .as_array()
                            .ok_or(BAD)?
                            .iter()
                            .map(|v| field(v, "text"))
                            .collect();
                        if !schema.is_valid(&serde_json::from_str(&text).map_err(|_| BAD)?) {
                            return Err(BAD);
                        }
                        message = true;
                        let mut added = item.clone();
                        added["content"] = json!([]);
                        added["status"] = json!("in_progress");
                        result.extend([json!({"type":"response.output_item.added","output_index":i,"item":added}),
 json!({"type":"response.output_text.delta","item_id":item["id"],"output_index":i,"content_index":0,"delta":text}),
 json!({"type":"response.output_text.done","item_id":item["id"],"output_index":i,"content_index":0,"text":text}),
 json!({"type":"response.output_item.done","output_index":i,"item":item})]);
                    }
                } else if field(item, "type").ends_with("_call") {
                    return Err(BAD);
                }
            }
            if !self.pending.is_empty()
                || (self.validator.is_some() && !message && emitted.is_empty())
            {
                return Err(BAD);
            }
        }
        result.push(e);
        Ok(result)
    }
}
