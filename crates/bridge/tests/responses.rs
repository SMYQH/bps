use bridge::{protocol::*, scheduler::*, *};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use tokio_tungstenite::{accept_async, tungstenite::Message};
use tokio_util::sync::CancellationToken;

#[test]
fn reject_unrepresentable_socks_authority() {
    assert!(matches!(
        client("socks5h://代理.example:1080"),
        Err("invalid_proxy")
    ));
    assert!(client("socks5://[::1]:1080").is_ok());
}

#[test]
fn reject_unpaired_and_mismatched_tool_history() {
    let call = json!({"type":"function_call","call_id":"c","name":"read","arguments":"{}"});
    let result = json!({"type":"custom_tool_call_output","call_id":"c","output":"text"});
    for input in [json!([call]), json!([call, result])] {
        assert!(prepare(&json!({"input":input}), "m", "medium").is_err());
    }
}

#[test]
fn reject_invalid_strict_schema_before_dispatch() {
    let tool = json!({"type":"function","name":"read","strict":true,"parameters":{"type":"bogus"}});
    assert!(matches!(
        prepare(&json!({"input":"go","tools":[tool]}), "m", "medium"),
        Err("invalid_schema")
    ));
}

#[test]
fn invalid_completion_envelopes_return_errors() {
    for response in [json!("oops"), json!(true), json!([])] {
        let mut prepared = prepare(&json!({"input":"go"}), "m", "medium").unwrap();
        assert_eq!(
            prepared.translate(json!({"type":"response.completed","response":response})),
            Err("invalid_output")
        );
    }
}

#[test]
fn strict_functions_validate_both_schema_aliases() {
    for alias in ["inputSchema", "input_schema"] {
        let request = json!({"input":"go","tools":[{"type":"function","name":"read","strict":true,
            (alias):{"type":"object","required":["path"]}}]});
        let call = |args: &str| {
            json!({"type":"response.completed","response":{"output":[
                {"type":"function_call","name":"read","call_id":"c","arguments":args}
            ]}})
        };
        let mut q = prepare(&request, "m", "medium").unwrap();
        assert_eq!(q.translate(call("{}")), Err("invalid_output"));
        assert!(q.translate(call(r#"{"path":"a"}"#)).is_ok());
    }
}

#[test]
fn duplicate_tools_compare_contracts_across_schema_aliases() {
    let mut request = json!({"input":"go","tools":[
        {"type":"function","name":"read","description":"old","parameters":{"type":"object"}},
        {"type":"function","name":"read","description":"new","metadata":{"label":"Read"},
            "input_schema":{"type":"object"}}
    ]});
    assert!(prepare(&request, "m", "medium").is_ok());
    request["tools"][1]["input_schema"]["required"] = json!(["path"]);
    assert!(prepare(&request, "m", "medium").is_err());
}

#[test]
fn catalog_excludes_local_metadata_but_preserves_tool_contracts() {
    let request = json!({
        "tools":[{"type":"function","name":"read","description":"Read a file",
            "strict":true,"input_schema":{"type":"object","properties":{"metadata":{"type":"string"}}},
            "metadata":{"label":"PRIVATE_LABEL"},"extra":"PRIVATE_FIELD"}],
        "input":[{"type":"additional_tools","tools":[{"type":"custom","name":"patch",
            "format":{"type":"text"},"metadata":"PRIVATE_CUSTOM"}]},{"role":"user","content":"go"}]
    });
    let q = prepare(&request, "m", "medium").unwrap();
    assert!(!q.body.to_string().contains("PRIVATE_"));
    let prompt = q.body["input"][0]["content"][0]["text"].as_str().unwrap();
    let tools: Value =
        serde_json::from_str(prompt.split_once("Catalog by exact key: ").unwrap().1).unwrap();
    assert_eq!(
        tools["read"]["parameters"],
        request["tools"][0]["input_schema"]
    );
    assert_eq!(tools["read"]["description"], "Read a file");
    assert_eq!(tools["read"]["strict"], true);
    assert_eq!(tools["patch"]["format"]["type"], "text");
}

#[test]
fn history_updates_cannot_reassign_a_dotted_tool_key() {
    let global = json!({"type":"function","name":"file.read"});
    let nested =
        json!({"type":"namespace","name":"file","tools":[{"type":"function","name":"read"}]});
    for (first, next) in [(&global, &nested), (&nested, &global)] {
        let request = json!({"tools":[first],"input":[{"type":"additional_tools","tools":[next]}]});
        assert!(prepare(&request, "m", "medium").is_err());
    }
    let update = json!({"type":"function","name":"file.read","strict":true,
        "parameters":{"type":"object","required":["path"]}});
    let request = json!({"tools":[global],"input":[{"type":"additional_tools","tools":[update]}]});
    let mut q = prepare(&request, "m", "medium").unwrap();
    assert_eq!(
        q.translate(json!({"type":"response.completed","response":{"output":[
            {"type":"function_call","name":"file.read","arguments":"{}","call_id":"c"}
        ]}})),
        Err("invalid_output")
    );
}

#[test]
fn dotted_tool_names_keep_the_declared_namespace() {
    let request = json!({"input":"go","tools":[
        {"type":"namespace","name":"workspace","tools":[{"type":"function","name":"file.read"}]}
    ]});
    let mut q = prepare(&request, "m", "medium").unwrap();
    let events = q.translate(json!({"type":"response.completed","response":{"output":[
        {"type":"function_call","namespace":"workspace","name":"file.read","call_id":"c","arguments":"{}"}
    ]}})).unwrap();
    for item in [
        &events[0]["item"],
        &events.last().unwrap()["response"]["output"][0],
    ] {
        assert_eq!(item["namespace"], "workspace");
        assert_eq!(item["name"], "file.read");
    }
}

#[test]
fn structured_answers_enforce_date_format() {
    let request = json!({"input":"go","text":{"format":{"type":"json_schema","name":"event",
        "schema":{"type":"object","properties":{"date":{"type":"string","format":"date"}}}}}});
    let answer = |text: &str| {
        json!({"type":"response.completed","response":{"output":[
            {"type":"message","id":"a","content":[part(text)]}
        ]}})
    };
    let mut q = prepare(&request, "m", "medium").unwrap();
    assert_eq!(
        q.translate(answer(r#"{"date":"2025-02-29"}"#)),
        Err("invalid_output")
    );
    assert!(q.translate(answer(r#"{"date":"2024-02-29"}"#)).is_ok());
}

#[test]
fn strict_function_dates_use_the_same_validation_as_structured_answers() {
    let request = json!({"input":"go","tools":[{"type":"function","name":"schedule","strict":true,
        "parameters":{"type":"object","properties":{"date":{"type":"string","format":"date"}}}}]});
    let event = |date: &str| {
        json!({"type":"response.completed","response":{"output":[
            {"type":"function_call","name":"schedule","call_id":"c","arguments":{"date":date}}
        ]}})
    };
    let mut q = prepare(&request, "m", "medium").unwrap();
    assert_eq!(q.translate(event("2025-02-29")), Err("invalid_output"));
    assert!(q.translate(event("2024-02-29")).is_ok());
}

#[test]
fn malformed_text_format_cannot_disable_validation() {
    for format in [
        json!({"schema":{}}),
        json!({"type":""}),
        json!({"type":42}),
        json!("text"),
    ] {
        let request = json!({"input":"go","text":{"format":format}});
        assert!(prepare(&request, "m", "medium").is_err(), "{format}");
    }
    for text in [
        json!(null),
        json!({}),
        json!({"format":null}),
        json!({"format":{"type":"text"}}),
    ] {
        assert!(prepare(&json!({"input":"go","text":text}), "m", "medium").is_ok());
    }
}

#[test]
fn strict_function_arguments_match_parameters() {
    let mut request = json!({"input":"go","tools":[{"type":"function","name":"read","strict":true,
        "parameters":{"type":"object","properties":{"path":{"type":"string"}},"required":["path"],"additionalProperties":false}}]});
    let completed = |args: Value| {
        json!({"type":"response.completed","response":{"output":[
            {"type":"function_call","name":"read","call_id":"c","arguments":args.to_string()}
        ]}})
    };
    for args in [json!({}), json!({"path":1}), json!({"path":"x","extra":1})] {
        assert_eq!(
            prepare(&request, "m", "medium")
                .unwrap()
                .translate(completed(args)),
            Err("invalid_output")
        );
    }
    assert!(prepare(&request, "m", "medium")
        .unwrap()
        .translate(completed(json!({"path":"x"})))
        .is_ok());
    request["tools"][0]["strict"] = json!(false);
    assert!(prepare(&request, "m", "medium")
        .unwrap()
        .translate(completed(json!({})))
        .is_ok());
}

#[test]
fn parallel_tool_calls_limits_completed_output() {
    let mut request = json!({"input":"go","tools":[{"type":"function","name":"read","parameters":{"type":"object"}}]});
    let call =
        |id: &str| json!({"type":"function_call","name":"read","call_id":id,"arguments":"{}"});
    let completed =
        |output: Value| json!({"type":"response.completed","response":{"output":output}});
    let pair = completed(json!([call("a"), call("b")]));
    assert!(prepare(&request, "m", "medium")
        .unwrap()
        .translate(pair.clone())
        .is_ok());
    request["parallel_tool_calls"] = json!(false);
    let mut q = prepare(&request, "m", "medium").unwrap();
    assert_eq!(q.translate(pair), Err("invalid_output"));
    assert!(q.translate(completed(json!([call("a")]))).is_ok());
    request["parallel_tool_calls"] = json!("false");
    assert!(prepare(&request, "m", "medium").is_err());
}

#[test]
fn context_management_respects_explicit_threshold_and_opt_out() {
    for policy in [
        json!([{"type":"compaction","compact_threshold":50000}]),
        json!([]),
    ] {
        let q = prepare(
            &json!({"input":"go","context_management":policy}),
            "m",
            "medium",
        )
        .unwrap();
        assert_eq!(q.body["context_management"], policy);
    }
    let q = prepare(&json!({"input":"go"}), "m", "medium").unwrap();
    assert_eq!(q.body["context_management"][0]["compact_threshold"], 200000);
    assert!(prepare(
        &json!({"input":"go","context_management":true}),
        "m",
        "medium"
    )
    .is_err());
}

fn plan_tool() -> Value {
    json!({"type":"function","name":"update_plan","parameters":{
        "type":"object","required":["plan"],"additionalProperties":false,
        "properties":{"explanation":{"type":"string"},"plan":{"type":"array","minItems":1,
        "items":{"type":"object","required":["step","status"],"additionalProperties":false,
        "properties":{"step":{"type":"string"},"status":{"enum":["pending","in_progress","completed"]}}}}}
    }})
}

fn plan_event(name: &str, args: Value) -> Value {
    json!({"type":"response.completed","response":{"output":[
        {"type":"function_call","name":name,"call_id":"c","arguments":args.to_string()}
    ]}})
}

#[test]
fn native_plan_aliases_match_declared_codex_schema() {
    let mut q = prepare(&json!({"input":"go","tools":[{"type":"namespace","name":"functions","tools":[plan_tool()]}]}),"m","medium").unwrap();
    let events = q.translate(plan_event("update_plan",json!({"summary":"Progress","plan":[
        {"title":"Read","status":"done"},{"description":"Edit","status":"in progress"},{"step":"Test","status":"todo"}
    ]}))).unwrap();
    let item = &events.last().unwrap()["response"]["output"][0];
    assert_eq!(item["namespace"], "functions");
    assert_eq!(item["arguments"], events[1]["delta"]);
    assert_eq!(
        serde_json::from_str::<Value>(item["arguments"].as_str().unwrap()).unwrap(),
        json!({"explanation":"Progress","plan":[{"step":"Read","status":"completed"},
            {"step":"Edit","status":"in_progress"},{"step":"Test","status":"pending"}]})
    );
}

#[test]
fn native_plan_rejects_ambiguous_or_incompatible_contracts() {
    let valid = json!({"plan":[{"step":"Read","status":"completed"}]});
    for tools in [
        json!([{"type":"function","name":"update_plan"}]),
        json!([plan_tool(),{"type":"namespace","name":"functions","tools":[plan_tool()]}]),
    ] {
        let mut q = prepare(&json!({"input":"go","tools":tools}), "m", "medium").unwrap();
        assert!(q
            .translate(plan_event("update_plan", valid.clone()))
            .is_err());
    }
    let mut q = prepare(&json!({"input":"go","tools":[plan_tool()]}), "m", "medium").unwrap();
    for args in [
        json!({"plan":[]}),
        json!({"plan":[{"step":"A","title":"B","status":"done"}]}),
        json!({"plan":[{"step":"A","status":"unexpected"}]}),
    ] {
        assert!(q
            .translate(plan_event("functions.update_plan", args))
            .is_err());
    }
}

#[test]
fn configuration_history_rejects_dropped_fields_even_with_an_override() {
    for update in [
        json!({"reasoning":{"effort":"low"},"tools":[]}),
        json!({"reasoning":{"effort":"low","mode":"fast"}}),
        json!({"reasoning":{"effort":"low","extra":true}}),
        json!({"reasoning":{"effort":"invalid"}}),
    ] {
        let mut item = update;
        item["type"] = json!("configuration_update");
        let request =
            json!({"input":[item,{"role":"user","content":"go"}],"reasoning":{"effort":"high"}});
        assert!(prepare(&request, "m", "medium").is_err());
    }
    let mut request = json!({"input":[{"type":"configuration_update","reasoning":{"effort":"low","mode":"standard"}},{"role":"user","content":"go"}]});
    assert_eq!(
        prepare(&request, "m", "medium").unwrap().body["reasoning_effort"],
        "low"
    );
    request["reasoning"] = json!({"effort":"high"});
    assert_eq!(
        prepare(&request, "m", "medium").unwrap().body["reasoning_effort"],
        "high"
    );
}

#[test]
fn model_rules_only_apply_to_the_selected_effort() {
    let mut request = json!({
        "input":[{"type":"configuration_update","reasoning":{"effort":" Ultra "}}],
        "reasoning":{"effort":" HIGH "}
    });
    let effort = |request: &Value, model| {
        prepare(request, model, "medium").map(|q| q.body["reasoning_effort"].clone())
    };
    for model in ["gpt-6.2-sol", "gpt-6.2-astra", "gpt-6-luna"] {
        assert_eq!(effort(&request, model), Ok(json!("high")));
    }
    request["reasoning"]["effort"] = json!("");
    assert_eq!(effort(&request, "gpt-6.2-sol"), Err("invalid_effort"));
    assert_eq!(effort(&request, "gpt-6-astra"), Ok(json!("xhigh")));
    request["input"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type":"configuration_update","reasoning":{"effort":" MAX "}}));
    assert_eq!(effort(&request, "gpt-6.2-sol"), Ok(json!("max")));
    assert_eq!(effort(&request, "gpt-6-astra"), Ok(json!("xhigh")));
    assert_eq!(
        effort(&json!({"input":"go","reasoning_effort":"  "}), "m"),
        Ok(json!("medium"))
    );
}

#[test]
fn direct_calls_respect_explicit_namespace_even_with_global_namesakes() {
    let mut q = prepare(
        &json!({"input":"go","tools":[
            {"type":"namespace","name":"workspace","tools":[
                {"type":"function","name":"read"},{"type":"custom","name":"patch"}
            ]},
            {"type":"function","name":"read"},{"type":"custom","name":"patch"}
        ]}),
        "m",
        "medium",
    )
    .unwrap();
    let events = q.translate(json!({"type":"response.completed","response":{"output":[
        {"type":"function_call","namespace":"workspace","name":"read","call_id":"a","arguments":"{}"},
        {"type":"custom_tool_call","namespace":"workspace","name":"patch","call_id":"b","input":"diff"}
    ]}})).unwrap();
    let output = &events.last().unwrap()["response"]["output"];
    assert_eq!(output[0]["namespace"], "workspace");
    assert_eq!(output[0]["name"], "read");
    assert_eq!(output[1]["namespace"], "workspace");
    assert_eq!(output[1]["name"], "patch");
    assert!(q.translate(json!({"type":"response.completed","response":{"output":[
        {"type":"function_call","namespace":"unknown","name":"read","call_id":"c","arguments":"{}"}
    ]}})).is_err());
}

#[test]
fn explicit_namespaces_cannot_resolve_to_dotted_or_global_names() {
    let mut q = prepare(&json!({"input":"go","tools":[
        {"type":"function","name":"workspace.read"},
        {"type":"custom","name":"patch"},
        {"type":"namespace","name":"workspace.files","tools":[{"type":"function","name":"write"}]},
        plan_tool()
    ]}), "m", "medium").unwrap();
    for item in [
        json!({"type":"function_call","namespace":"workspace","name":"read","arguments":"{}"}),
        json!({"type":"custom_tool_call","namespace":"functions","name":"patch","input":"diff"}),
        json!({"type":"function_call","namespace":"workspace","name":"files.write","arguments":"{}"}),
        json!({"type":"function_call","namespace":"functions","name":"update_plan",
            "arguments":{"plan":[{"step":"Test","status":"done"}]}}),
    ] {
        let mut item = item;
        item["call_id"] = json!("a");
        assert_eq!(
            q.translate(json!({"type":"response.completed","response":{"output":[item]}})),
            Err("invalid_output")
        );
    }
}

#[test]
fn relayed_calls_require_unambiguous_names_and_arguments() {
    let mut q = prepare(
        &json!({"input":"go","tools":[
            {"type":"function","name":"read"},{"type":"function","name":"write"}
        ]}),
        "m",
        "medium",
    )
    .unwrap();
    let event = |code: Value| {
        json!({"type":"response.completed","response":{"output":[
            {"type":"function_call","name":"run_officejs","call_id":"c",
             "arguments":{"code":code.to_string()}}
        ]}})
    };
    for code in [
        json!({"name":"read","tool":"write","arguments":{}}),
        json!({"name":"read","arguments":{},"args":{"path":"other"}}),
        json!({"name":"read","arguments":{},"args":{}}),
        json!({"name":"read","tool":false,"arguments":{}}),
        json!({"name":"functions.read","arguments":{}}),
    ] {
        assert_eq!(q.translate(event(code)), Err("invalid_output"));
    }
    for code in [
        json!({"tool":"read","args":{"path":"a"}}),
        json!({"tool":"read","name":"read","arguments":{"path":"a"}}),
    ] {
        let events = q.translate(event(code)).unwrap();
        assert_eq!(events[0]["item"]["name"], "read");
        assert_eq!(events[1]["delta"], r#"{"path":"a"}"#);
    }
}

#[test]
fn display_prefix_fallback_preserves_the_resolved_namespace() {
    let mut q = prepare(
        &json!({"input":"read","tools":[
            {"type":"namespace","name":"workspace","tools":[{"type":"function","name":"read"}]},
            {"type":"function","name":"read"}
        ]}),
        "m",
        "medium",
    )
    .unwrap();
    let out = q.translate(json!({"type":"response.completed","response":{"output":[
        {"type":"function_call","name":"functions.workspace.read","call_id":"a","arguments":"{}"}
    ]}})).unwrap();
    for item in [
        &out[0]["item"],
        &out[3]["item"],
        &out[4]["response"]["output"][0],
    ] {
        assert_eq!(item["name"], "read");
        assert_eq!(item["namespace"], "workspace");
    }
}

fn structured_format() -> Value {
    json!({"type":"json_schema","schema":{"type":"object","required":["x"]}})
}
fn structured() -> Prepared {
    prepare(
        &json!({"input":"go","text":{"format":structured_format()}}),
        "m",
        "medium",
    )
    .unwrap()
}
fn part(text: &str) -> Value {
    json!({"type":"output_text","text":text})
}
#[test]
fn structured_snapshots_restore_the_requested_format() {
    for format in [
        json!({"type":"json_object"}),
        json!({"type":"json_schema","name":"answer","strict":true,"schema":{"type":"object"}}),
    ] {
        let mut q = prepare(
            &json!({"input":"go","text":{"format":format}}),
            "m",
            "medium",
        )
        .unwrap();
        assert!(q.body.get("text").is_none());
        for kind in [
            "response.created",
            "response.in_progress",
            "response.incomplete",
            "response.completed",
        ] {
            let mut event = json!({"type":kind,"response":{"output":[]}});
            if kind == "response.completed" {
                event["response"]["output"] = json!([{"type":"message","content":[part("{}")]}]);
                event["response"]["text"] = json!({"format":{"type":"text"},"verbosity":"low"});
            }
            let events = q.translate(event).unwrap();
            let text = &events.last().unwrap()["response"]["text"];
            assert_eq!(text["format"], format);
            if kind == "response.completed" {
                assert_eq!(text["verbosity"], "low");
            }
        }
    }
}
#[test]
fn commentary_does_not_corrupt_a_structured_final_answer() {
    let mut event = json!({"type":"response.completed","response":{"output":[
        {"type":"message","id":"a","phase":"commentary","content":[part("Checking.")]},
        {"type":"message","id":"b","phase":"final_answer","content":[part(r#"{"x":1}"#)]}
    ]}});
    let events = structured().translate(event.clone()).unwrap();
    let text: String = events
        .iter()
        .filter(|e| e["type"] == "response.output_text.delta")
        .map(|e| e["delta"].as_str().unwrap())
        .collect();
    assert_eq!(text, r#"{"x":1}"#);
    assert_eq!(
        events.last().unwrap()["response"]["output"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    event["response"]["output"][1]["content"] = json!([part("{}")]);
    assert_eq!(structured().translate(event.clone()), Err("invalid_output"));
    event["response"]["output"].as_array_mut().unwrap().pop();
    assert_eq!(structured().translate(event.clone()), Err("invalid_output"));
}

#[test]
fn structured_answer_requires_one_json_value_across_all_messages() {
    let out = json!({"type":"response.completed","response":{"output":[
        {"type":"message","id":"a","content":[part(r#"{"x":1}"#)]},
        {"type":"message","id":"b","content":[part(r#"{"x":2}"#)]}
    ]}});
    assert!(structured().translate(out).is_err());
}
#[test]
fn split_structured_answer_preserves_part_boundaries() {
    let mut out = json!({"type":"response.completed","response":{"output":[
        {"type":"message","id":"a","content":[part("{"),part("\"x\":")]},
        {"type":"message","id":"b","content":[part("1}")]}
    ]}});
    let events = structured().translate(out.clone()).unwrap();
    let deltas: Vec<_> = events
        .iter()
        .filter(|event| event["type"] == "response.output_text.delta")
        .map(|e| {
            json!([
                e["item_id"],
                e["output_index"],
                e["content_index"],
                e["delta"]
            ])
        })
        .collect();
    assert_eq!(
        json!(deltas),
        json!([["a", 0, 0, "{"], ["a", 0, 1, "\"x\":"], ["b", 1, 0, "1}"]])
    );
    out["response"]["text"] = json!({"format":structured_format()});
    assert_eq!(events.last(), Some(&out));
}
#[test]
fn structured_refusal_is_preserved_without_parsing_it_as_json() {
    let mut out = json!({"type":"response.completed","response":{"output":[
        {"type":"message","id":"a","content":[{"type":"refusal","refusal":"declined"}]}
    ]}});
    let mut q = structured();
    let events = q.translate(out.clone()).unwrap();
    out["response"]["text"] = json!({"format":structured_format()});
    assert_eq!(events.last(), Some(&out));
    assert!(events
        .iter()
        .any(|e| e["type"] == "response.refusal.delta" && e["delta"] == "declined"));
    assert!(!events
        .iter()
        .any(|e| e["type"] == "response.output_text.delta"));
}
#[test]
fn structured_refusal_deltas_wait_for_authoritative_output() {
    assert!(structured()
        .translate(json!({"type":"response.refusal.delta","delta":"early"}))
        .unwrap()
        .is_empty());
}

#[test]
fn structured_tool_turn_accepts_progress_and_validates_explicit_final_answers() {
    let request = json!({"input":"go","text":{"format":{"type":"json_object"}},
        "tools":[{"type":"function","name":"read"}]});
    let call = json!({"type":"function_call","name":"read","call_id":"c","arguments":"{}"});
    let progress =
        json!({"type":"message","id":"msg","phase":"commentary","content":[part("Checking.")]});
    let mut event = json!({"type":"response.completed","response":{"output":[progress, call]}});
    let mut q = prepare(&request, "m", "medium").unwrap();
    let events = q.translate(event.clone()).unwrap();
    assert!(events
        .iter()
        .any(|e| e["type"] == "response.output_text.delta" && e["delta"] == "Checking."));
    assert_eq!(
        events.last().unwrap()["response"]["output"][1]["name"],
        "read"
    );
    event["response"]["output"][0]["phase"] = json!("final_answer");
    assert_eq!(q.translate(event), Err("invalid_output"));
}

#[test]
fn snapshots_hide_native_calls_and_unvalidated_messages() {
    let message = json!({"type":"message","content":[part("not JSON")]});
    let reasoning = json!({"type":"reasoning","summary":[]});
    for kind in [
        "response.created",
        "response.in_progress",
        "response.incomplete",
    ] {
        let event = json!({"type":kind,"response":{"id":"r","output":[
            {"type":"function_call","name":"run_officejs","arguments":"partial"},
            {"type":"custom_tool_call","input":"partial"},message,reasoning
        ]}});
        let filtered = structured().translate(event.clone()).unwrap();
        assert_eq!(filtered[0]["response"]["output"], json!([reasoning]));
        assert_eq!(filtered[0]["response"]["id"], "r");
        let mut plain = prepare(&json!({"input":"go"}), "m", "medium").unwrap();
        let visible = plain.translate(event).unwrap();
        assert_eq!(
            visible[0]["response"]["output"],
            json!([message, reasoning])
        );
    }
    let delta = json!({"type":"response.output_text.delta","delta":"text"});
    let mut plain = prepare(&json!({"input":"go"}), "m", "medium").unwrap();
    assert_eq!(plain.translate(delta.clone()).unwrap(), vec![delta]);
}

#[test]
fn completed_response_never_promotes_an_unfinished_tool_call() {
    let request = json!({"input":"go","tools":[{"type":"function","name":"read"},
        {"type":"custom","name":"patch"}]});
    for call in [
        json!({"type":"function_call","name":"read","call_id":"a","arguments":"{}"}),
        json!({"type":"custom_tool_call","name":"patch","call_id":"b","input":"text"}),
    ] {
        let mut q = prepare(&request, "m", "medium").unwrap();
        let mut event = json!({"type":"response.completed","response":{"output":[call]}});
        for status in ["incomplete", "in_progress", "failed"] {
            event["response"]["output"][0]["status"] = json!(status);
            assert_eq!(q.translate(event.clone()), Err("invalid_output"));
        }
        event["response"]["output"][0]["status"] = json!("completed");
        assert!(q.translate(event.clone()).is_ok());
        event["response"]["status"] = json!("incomplete");
        assert_eq!(q.translate(event), Err("invalid_output"));
    }
}

#[test]
fn incomplete_never_dispatches_partial_tool_calls() {
    let mut q = prepare(&json!({"input":"hi"}), "m", "medium").unwrap();
    let events = q.translate(json!({"type":"response.incomplete","response":{
        "status":"incomplete","output":[{"type":"message","content":[]},{"type":"function_call","name":"run_officejs","arguments":"{"}]
    }})).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0]["response"]["output"],
        json!([{"type":"message","content":[]}])
    );
}

#[test]
fn tool_events_in_order() {
    let mut q = prepare(
        &json!({"model":"m","input":"hi","tools":[{"type":"function","name":"list"}]}),
        "m",
        "medium",
    )
    .unwrap();
    let native = json!({"type":"function_call","name":"run_officejs","id":"fc_1","call_id":"c","arguments":{"code":{"name":"list","arguments":{}}}});
    assert!(q
        .translate(json!({"type":"response.output_item.done","item":native}))
        .unwrap()
        .is_empty());
    let out = q
        .translate(json!({"type":"response.completed","response":{"output":[native]}}))
        .unwrap();
    assert_eq!(out.len(), 5);
    assert_eq!(out[0]["item"]["name"], "list");
    assert_eq!(out[1]["delta"], "{}");
    assert_eq!(out[4]["response"]["output"][0]["name"], "list");
}
#[test]
fn unsupported_input_and_structured() {
    for input in [
        json!([{"type":"item_reference"}]),
        json!([{"role":"user","content":[{"type":"input_image","image_url":"data:x"}]}]),
    ] {
        assert!(prepare(&json!({"input":input}), "m", "medium").is_err())
    }
    let mut q=prepare(&json!({"input":"ok","text":{"format":{"type":"json_schema","schema":{"type":"object","required":["x"]}}}}),"m","medium").unwrap();
    assert!(q
        .translate(json!({"type":"response.output_text.delta","delta":"wrong"}))
        .unwrap()
        .is_empty());
    assert!(q.translate(json!({"type":"response.completed","response":{"output":[{"type":"message","content":[{"type":"output_text","text":"{}"}]}]}})).is_err())
}
#[tokio::test]
async fn local_key_optional() {
    for key in ["", "test"] {
        let (url, cancel, _) = server(key, "http://127.0.0.1:1".into()).await;
        let c = client("").unwrap();
        let req = || c.post(&url).json(&json!({"model":"m","input":"hi"}));
        assert_eq!(
            req()
                .header("Host", "other.net")
                .send()
                .await
                .unwrap()
                .status(),
            403
        );
        assert_eq!(
            req()
                .header("Origin", "https://evil.test")
                .send()
                .await
                .unwrap()
                .status(),
            403
        );
        assert_eq!(
            req().send().await.unwrap().status(),
            if key.is_empty() { 502 } else { 401 }
        );
        cancel.cancel();
    }
}
#[tokio::test]
async fn models_list_respects_local_access_and_exposes_only_configured_models() {
    for key in ["", "test"] {
        let (url, cancel, records) = server(key, "http://127.0.0.1:1".into()).await;
        let url = url.replace("/responses", "/models");
        let c = client("").unwrap();
        let get = || c.get(&url).bearer_auth(key);
        if !key.is_empty() {
            assert_eq!(c.get(&url).send().await.unwrap().status(), 401);
            assert_eq!(
                c.get(&url)
                    .bearer_auth("wrong")
                    .send()
                    .await
                    .unwrap()
                    .status(),
                401
            );
        }
        for (name, value) in [
            ("host", "other.net"),
            ("origin", "https://other.net"),
            ("sec-fetch-site", "same-origin"),
        ] {
            assert_eq!(
                get().header(name, value).send().await.unwrap().status(),
                403
            );
        }
        let response = if key.is_empty() { c.get(&url) } else { get() }
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let list = response.json::<Value>().await.unwrap();
        assert_eq!(list["object"], "list");
        let models = list["data"].as_array().unwrap();
        assert_eq!(models.len(), 2);
        for (entry, id) in models.iter().zip(["m", "restricted"]) {
            assert_eq!(entry["id"], id);
            assert_eq!(entry["object"], "model");
            assert!(entry["created"].is_i64());
            assert!(entry["owned_by"].is_string());
            assert!(entry.get("accounts").is_none());
            assert!(entry.get("effort").is_none());
        }
        assert!(records.lock().unwrap().is_empty());
        cancel.cancel();
        assert_eq!(get().send().await.unwrap().status(), 503);
    }
}
async fn server(
    key: &str,
    endpoint: String,
) -> (String, CancellationToken, Arc<Mutex<Vec<Summary>>>) {
    test_server(key, endpoint, Default::default()).await
}
async fn test_server(
    key: &str,
    endpoint: String,
    capture: TestCapture,
) -> (String, CancellationToken, Arc<Mutex<Vec<Summary>>>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1/responses", l.local_addr().unwrap());
    let pool = Pool::default();
    pool.replace(
        ["one", "two"]
            .map(|s| Route {
                id: s.into(),
                token: s.into(),
                weight: 1,
                expires: None,
            })
            .to_vec(),
    );
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let r = recorded.clone();
    let b = Bridge {
        endpoint,
        pool,
        key: key.into(),
        limit: 4,
        models: vec![
            Model {
                id: "m".into(),
                effort: "medium".into(),
                accounts: vec![],
            },
            Model {
                id: "restricted".into(),
                effort: "medium".into(),
                accounts: vec!["one".into()],
            },
        ],
        client: client("").unwrap(),
        report: Arc::new(move |s| r.lock().unwrap().push(s)),
        capture,
        cancel: CancellationToken::new(),
    };
    let cancel = b.cancel.clone();
    tokio::spawn(async move { axum::serve(l, b.router()).await.unwrap() });
    (url, cancel, recorded)
}
#[tokio::test]
async fn playground_captures_only_its_own_unmodified_websocket_frames() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let capture = TestCapture::default();
    let (id, trace) = capture.begin();
    let (url, _, records) = test_server(
        "",
        format!("http://{}", listener.local_addr().unwrap()),
        capture,
    )
    .await;
    let raw = r#" {"type":"error","message":"private","code":"request_rejected"} "#;
    let heartbeat = r#"{"type":"basispoints.response.heartbeat"}"#;
    let worker = tokio::spawn(async move {
        let mut ws = accept_async(listener.accept().await.unwrap().0)
            .await
            .unwrap();
        let request = ws.next().await.unwrap().unwrap().into_text().unwrap();
        for frame in [heartbeat, raw] {
            ws.send(Message::text(frame)).await.unwrap();
        }
        request
    });
    let result = client("")
        .unwrap()
        .post(&url)
        .header("x-smarter-test", &id)
        .json(&json!({"input":"sample"}))
        .send()
        .await
        .unwrap();
    assert!(!result.text().await.unwrap().contains("private"));
    let sent = worker.await.unwrap();
    client("")
        .unwrap()
        .post(&url)
        .header("x-smarter-test", &id)
        .json(&json!({"input":"sample","model":"restricted"}))
        .send()
        .await
        .unwrap();
    let rows = records.lock().unwrap();
    assert!(rows[0].test);
    assert!(!rows[1].test);
    let data = trace.lock().unwrap();
    assert_eq!(data.request, sent.as_str());
    assert_eq!(data.response, format!("{heartbeat}\n{raw}"));
}
#[tokio::test]
async fn output_limit_rejected_before_handshake() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (url, _, records) = server("", format!("http://{}", listener.local_addr().unwrap())).await;
    let client = client("").unwrap();
    let request = client
        .post(url)
        .json(&json!({"input":"hi","max_output_tokens":32}))
        .send();
    let response = tokio::select! {
        _=listener.accept()=>panic!("unexpected upstream handshake"),
        result=request=>result.unwrap()
    };
    assert_eq!(response.status(), 400);
    assert_eq!(
        response.json::<Value>().await.unwrap()["error"]["code"],
        "unsupported_max_output_tokens"
    );
    assert!(records.lock().unwrap().is_empty());
}
#[tokio::test]
async fn last_handshake_failure_preserves_only_status_and_bounded_retry_hint() {
    use axum::{http::StatusCode, routing::get, Router};
    use std::sync::atomic::{AtomicUsize, Ordering};

    const REVOKED: &str = r#"{"error":{"code":"token_revoked","message":"private"}}"#;
    for (last, hint, expected, retry) in [
        (401, "17", 401, Some("17")),
        (403, "private", 403, None),
        (409, "0", 409, None),
        (429, "9999999", 429, Some("604800")),
        (503, "31", 503, Some("31")),
        (302, "5", 502, Some("5")),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (url, _, records) =
            server("", format!("http://{}", listener.local_addr().unwrap())).await;
        let attempts = Arc::new(AtomicUsize::new(0));
        let count = attempts.clone();
        let app = Router::new().route(
            "/",
            get(move || {
                let n = count.fetch_add(1, Ordering::SeqCst);
                async move {
                    let (status, hint) = if n == 0 { (429, "11") } else { (last, hint) };
                    let body = if status == 401 { REVOKED } else { "private" };
                    (
                        StatusCode::from_u16(status).unwrap(),
                        [("retry-after", hint), ("location", "/private")],
                        body,
                    )
                }
            }),
        );
        let worker = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let res = client("")
            .unwrap()
            .post(url)
            .json(&json!({"input":"go"}))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), expected);
        assert_eq!(
            res.headers()
                .get("retry-after")
                .map(|h| h.to_str().unwrap()),
            retry
        );
        assert!(!res.headers().contains_key("location"));
        let body = res.json::<Value>().await.unwrap();
        assert_eq!(body["error"]["code"], "upstream_handshake");
        assert!(!body.to_string().contains("private"));
        assert!(!body.to_string().contains("token_revoked"));
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
        let rows = records.lock().unwrap();
        assert_eq!(rows.len(), 1);
        let detail = if last == 401 {
            assert_eq!(rows[0].outcome, "HTTP 401 token_revoked");
            REVOKED
        } else {
            assert_eq!(rows[0].outcome, format!("HTTP {last}"));
            "private"
        };
        assert_eq!(
            rows[0].upstream_error.as_deref(),
            Some(format!("HTTP 429\nprivate\n\nHTTP {last}\n{detail}").as_str())
        );
        worker.abort();
    }
}

async fn terminal_response(event: Value, stream: bool) -> Value {
    use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (url, _, records) = server("", format!("http://{}", listener.local_addr().unwrap())).await;
    let expected_error = (event["type"] == "error"
        || event["type"] == "response.failed"
        || !event["error"].is_null()
        || !event["response"]["error"].is_null())
    .then(|| event.to_string());
    let worker = tokio::spawn(async move {
        let mut ws = accept_async(listener.accept().await.unwrap().0)
            .await
            .unwrap();
        ws.next().await.unwrap().unwrap();
        ws.send(Message::text(event.to_string())).await.unwrap();
        let frame = tokio::time::timeout(std::time::Duration::from_secs(3), ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(matches!(frame, Message::Close(Some(close)) if close.code == CloseCode::Normal));
        ws.flush().await.unwrap();
    });
    let original = format!(r#"{{ "input": "go", "stream": {stream} }}"#);
    let response = client("")
        .unwrap()
        .post(url)
        .timeout(std::time::Duration::from_secs(5))
        .header("content-type", "application/json")
        .body(original.clone())
        .send()
        .await
        .unwrap();
    let status = response.status();
    let body = response.text().await.unwrap();
    worker.await.unwrap();
    assert!(!body.contains("private"));
    assert_eq!(records.lock().unwrap()[0].upstream_error, expected_error);
    let result = if stream {
        assert_eq!(status, 200);
        let data = body
            .lines()
            .find_map(|line| line.strip_prefix("data: "))
            .unwrap();
        let event: Value = serde_json::from_str(data).unwrap();
        event["response"].clone()
    } else {
        let value: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(status, if value["error"].is_null() { 200 } else { 502 });
        value
    };
    let rows = records.lock().unwrap();
    let row = &rows[0];
    if result["status"] == "completed" {
        let saved = row.success.as_ref().unwrap();
        assert_eq!(saved.request, original);
        assert_eq!(
            serde_json::from_str::<Value>(&saved.response).unwrap(),
            result
        );
        assert!(serde_json::to_value(row).unwrap().get("success").is_none());
    } else {
        assert!(row.success.is_none());
    }
    result
}

#[tokio::test]
async fn upstream_failures_expose_only_known_codes_in_both_response_modes() {
    for stream in [false, true] {
        for (event, code) in [
            (
                json!({"type":"error","code":"unsupported_model","message":"private"}),
                "unsupported_model",
            ),
            (
                json!({"type":"error","error":{"code":"unsupported_parameter","message":"private"}}),
                "unsupported_parameter",
            ),
            (
                json!({"type":"response.failed","response":{"error":{"code":"permission_denied","message":"private"}}}),
                "permission_denied",
            ),
            (
                json!({"type":"response.incomplete","response":{"error":{"code":"rate_limit_exceeded","message":"private"}}}),
                "rate_limit_exceeded",
            ),
            (
                json!({"type":"response.incomplete","error":{"code":"private","message":"private"}}),
                if stream {
                    "server_error"
                } else {
                    "generation_failed"
                },
            ),
            (
                json!({"type":"error","code":"rate_limit_exceeded"}),
                "rate_limit_exceeded",
            ),
            (
                json!({"type":"error","code":"private","message":"private"}),
                if stream {
                    "server_error"
                } else {
                    "generation_failed"
                },
            ),
        ] {
            assert_eq!(
                terminal_response(event, stream).await["error"]["code"],
                code
            );
        }
    }
}

#[tokio::test]
async fn successful_and_incomplete_generations_close_normally() {
    for status in ["completed", "incomplete"] {
        let event =
            json!({"type":format!("response.{status}"),"response":{"status":status,"output":[]}});
        for stream in [false, true] {
            assert_eq!(
                terminal_response(event.clone(), stream).await["status"],
                status
            );
        }
    }
}

#[tokio::test]
async fn unacknowledged_close_is_bounded() {
    use tokio::io::AsyncReadExt;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (url, _, _) = server("", format!("http://{}", listener.local_addr().unwrap())).await;
    let worker = tokio::spawn(async move {
        let mut ws = accept_async(listener.accept().await.unwrap().0)
            .await
            .unwrap();
        ws.next().await.unwrap().unwrap();
        ws.send(Message::text(
            r#"{"type":"response.completed","response":{"output":[]}}"#,
        ))
        .await
        .unwrap();
        assert!(matches!(ws.next().await, Some(Ok(Message::Close(Some(_))))));
        // Read the transport directly so tungstenite cannot flush its queued acknowledgement.
        let mut buffer = [0u8; 1];
        assert_eq!(ws.get_mut().read(&mut buffer).await.unwrap(), 0);
    });
    let res = client("")
        .unwrap()
        .post(url)
        .json(&json!({"input":"go"}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    tokio::time::timeout(std::time::Duration::from_secs(3), worker)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn eligible_alternate_completes_once_after_failed_handshake() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (url, _, records) = server("", format!("http://{}", listener.local_addr().unwrap())).await;
    let worker = tokio::spawn(async move {
        drop(listener.accept().await.unwrap());
        let mut ws = accept_async(listener.accept().await.unwrap().0)
            .await
            .unwrap();
        let frame = ws.next().await.unwrap().unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(frame.to_text().unwrap()).unwrap()["type"],
            "response.create"
        );
        ws.send(Message::text(
            json!({"type":"response.completed","response":{"output":[],"status":"completed"}})
                .to_string(),
        ))
        .await
        .unwrap();
    });
    let response = client("")
        .unwrap()
        .post(url)
        .timeout(std::time::Duration::from_secs(5))
        .json(&json!({"input":"hi"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.json::<Value>().await.unwrap()["status"],
        "completed"
    );
    worker.await.unwrap();
    let rows = records.lock().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].outcome, "ok");
}
#[tokio::test]
async fn session_cache_reuses_prefix_without_leaking_session_or_overriding_client_key() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (url, _, records) = server("", format!("http://{}", listener.local_addr().unwrap())).await;
    let client = client("").unwrap();
    let mut keys = Vec::new();
    for (header, session, key) in [
        ("session-id", "private-A", None),
        ("session_id", "private-A", None),
        ("thread-id", "private-A", Some(" ")),
        ("session-id", "private-B", None),
        ("session-id", "private-A", Some("private-explicit")),
        ("session-id", "private-B", Some("private-explicit")),
    ] {
        let mut request = json!({"model":"restricted","input":format!("turn {}",keys.len())});
        if let Some(key) = key {
            request["prompt_cache_key"] = json!(key);
        }
        let send = client
            .post(&url)
            .header(header, session)
            .json(&request)
            .send();
        let upstream = async {
            let mut ws = accept_async(listener.accept().await.unwrap().0)
                .await
                .unwrap();
            let raw = ws.next().await.unwrap().unwrap().into_text().unwrap();
            let body: Value = serde_json::from_str(&raw).unwrap();
            assert!(!raw.contains("private-"));
            ws.send(Message::text(
                json!({"type":"response.completed","response":{"output":[]}}).to_string(),
            ))
            .await
            .unwrap();
            body["prompt_cache_key"].clone()
        };
        let (response, key) = tokio::join!(send, upstream);
        assert_eq!(response.unwrap().status(), 200);
        keys.push(key);
    }
    assert!(keys[0].as_str().is_some_and(|k| k.starts_with("bps-")));
    assert_eq!(keys[0], keys[1]);
    assert_eq!(keys[0], keys[2]);
    assert_ne!(keys[0], keys[3]);
    assert_ne!(keys[0], keys[4]);
    assert_eq!(keys[4], keys[5]);
    assert!(records
        .lock()
        .unwrap()
        .iter()
        .all(|r| r.cached_input.is_none()));
}
#[tokio::test]
async fn cache_keys_are_stable_per_account_and_output_errors_are_redacted() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (url, _, records) = server("", format!("http://{}", listener.local_addr().unwrap())).await;
    let client = client("").unwrap();
    let mut keys = Vec::new();
    for key in ["private-key", "private-key", "different-key", ""] {
        let send = client
            .post(&url)
            .json(&json!({"model":"restricted","input":"hi","stream":true,"prompt_cache_key":key}))
            .send();
        let upstream = async {
            let mut ws = accept_async(listener.accept().await.unwrap().0)
                .await
                .unwrap();
            let request = ws.next().await.unwrap().unwrap().into_text().unwrap();
            let body: Value = serde_json::from_str(&request).unwrap();
            let invalid = json!({"type":"response.output_item.added","item":{"type":"private_call","name":"private-name"}});
            ws.send(Message::text(invalid.to_string())).await.unwrap();
            body
        };
        let (response, body) = tokio::join!(send, upstream);
        let text = response.unwrap().text().await.unwrap();
        assert!(text.contains("invalid_output"));
        assert!(!text.contains("private"));
        assert!(!body.to_string().contains("private-key"));
        keys.push(body["prompt_cache_key"].clone());
    }
    assert!(keys[0].is_string());
    assert_eq!(keys[0], keys[1]);
    assert_ne!(keys[0], keys[2]);
    assert!(keys[3].is_null());
    let rows = records.lock().unwrap();
    assert_eq!(rows.len(), 4);
    assert!(rows
        .iter()
        .all(|r| r.outcome == "invalid_output/unsupported_call"));
    assert!(!serde_json::to_string(&*rows).unwrap().contains("private"));
}
#[tokio::test]
async fn rejected_grants_cannot_open_another_socket_during_cooldown() {
    for event in [
        json!({"type":"error","code":"request_rejected","retry_after":1,"message":"private"}),
        json!({"type":"error","error":{"code":"request_rejected"}}),
        json!({"type":"response.failed","response":{"error":{"code":"request_rejected"}}}),
        json!({"type":"response.incomplete","response":{"error":{"code":"request_rejected"}}}),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (url, _, records) =
            server("", format!("http://{}", listener.local_addr().unwrap())).await;
        let client = client("").unwrap();
        let send = || {
            client
                .post(&url)
                .json(&json!({"model":"restricted","input":"hi"}))
                .send()
        };
        let raw = format!("  {event}\n");
        let reject = async {
            let mut ws = accept_async(listener.accept().await.unwrap().0)
                .await
                .unwrap();
            ws.next().await.unwrap().unwrap();
            ws.send(Message::text(raw.clone())).await.unwrap();
        };
        let (response, ()) = tokio::join!(send(), reject);
        assert_eq!(response.unwrap().status(), 502);
        tokio::select! {
            _=listener.accept()=>panic!("rejected grant dialed again"),
            response=send()=>assert_eq!(response.unwrap().status(),409),
        }
        {
            let rows = records.lock().unwrap();
            assert_eq!(rows[0].outcome, "request_rejected");
            assert_eq!(rows[0].upstream_error.as_ref(), Some(&raw));
            assert!(rows[1].upstream_error.is_none());
        }
        if event["retry_after"] == 1 {
            tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
            tokio::select! {
                accepted=listener.accept()=> { accepted.unwrap(); }
                _=send()=>panic!("token still blocked after cooldown"),
                _=tokio::time::sleep(std::time::Duration::from_secs(3))=>panic!("no new socket"),
            }
        }
    }
}

#[tokio::test]
async fn top_level_rate_limit_cools_the_only_eligible_account() {
    assert_rate_limit_cooldown(json!({"type":"error","code":"rate_limit_exceeded"})).await;
}

#[tokio::test]
async fn incomplete_rate_limit_cools_the_only_eligible_account() {
    assert_rate_limit_cooldown(json!({"type":"response.incomplete","response":{
        "error":{"code":"rate_limit_exceeded","retry_after":120}
    }}))
    .await;
}

async fn assert_rate_limit_cooldown(event: Value) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (url, _, records) = server("", format!("http://{}", listener.local_addr().unwrap())).await;
    let worker = tokio::spawn(async move {
        let mut ws = accept_async(listener.accept().await.unwrap().0)
            .await
            .unwrap();
        ws.next().await.unwrap().unwrap();
        ws.send(Message::text(event.to_string())).await.unwrap();
    });
    let client = client("").unwrap();
    let send = || {
        client
            .post(&url)
            .json(&json!({"model":"restricted","input":"hi"}))
            .send()
    };
    assert_eq!(send().await.unwrap().status(), 502);
    worker.await.unwrap();
    assert_eq!(records.lock().unwrap()[0].outcome, "limited");
    assert_eq!(send().await.unwrap().status(), 429);
}

#[tokio::test]
async fn ineligible_alternate_preserves_handshake_failure() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (url, _, records) = server("", format!("http://{}", listener.local_addr().unwrap())).await;
    let worker = tokio::spawn(async move {
        drop(listener.accept().await.unwrap());
    });
    let r = client("")
        .unwrap()
        .post(url)
        .json(&json!({"model":"restricted","input":"hi"}))
        .send()
        .await
        .unwrap();
    worker.await.unwrap();
    assert_eq!(r.status(), 502);
    assert_eq!(
        r.json::<Value>().await.unwrap()["error"]["code"],
        "upstream_handshake"
    );
    let rows = records.lock().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].account, "one");
    assert_eq!(rows[0].outcome, "HTTP 502");
}
#[tokio::test]
async fn incomplete_preserves_response_and_usage() {
    for stream in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (url, _, records) =
            server("", format!("http://{}", listener.local_addr().unwrap())).await;
        let response = json!({"id":"resp_1","status":"incomplete","incomplete_details":{"reason":"max_output_tokens"},
            "output":[{"type":"message","content":[{"type":"output_text","text":"partial"}]}],
            "usage":{"input_tokens":11,"input_tokens_details":{"cached_tokens":8},"output_tokens":3}});
        let event = json!({"type":"response.incomplete","response":response});
        let worker = tokio::spawn(async move {
            let mut ws = accept_async(listener.accept().await.unwrap().0)
                .await
                .unwrap();
            ws.next().await.unwrap().unwrap();
            ws.send(Message::text(event.to_string())).await.unwrap();
        });
        let r = client("")
            .unwrap()
            .post(url)
            .json(&json!({"input":"hi","stream":stream}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        if stream {
            let text = r.text().await.unwrap();
            assert!(text.contains("event: response.incomplete"));
            let payload = text.lines().find_map(|l| l.strip_prefix("data: ")).unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(payload).unwrap()["response"],
                response
            );
        } else {
            assert_eq!(r.json::<Value>().await.unwrap(), response);
        }
        worker.await.unwrap();
        let rows = records.lock().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].outcome, "incomplete");
        assert_eq!((rows[0].input, rows[0].output), (Some(11), Some(3)));
        assert_eq!(rows[0].cached_input, Some(8));
    }
}

#[tokio::test]
async fn disconnect_after_submit_is_final() {
    for success in [false, true] {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (url, _, records) =
            server("local", format!("http://{}", l.local_addr().unwrap())).await;
        let worker = tokio::spawn(async move {
            let mut ws = accept_async(l.accept().await.unwrap().0).await.unwrap();
            let v: Value =
                serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
            assert_eq!(v["type"], "response.create");
            if !success {
                ws.send(Message::text(
                    json!({"type":"response.created","response":{"id":"resp_disconnect"}})
                        .to_string(),
                ))
                .await
                .unwrap();
            }
            ws.send(Message::text(
                json!({"type":"response.output_text.delta","delta":"abc"}).to_string(),
            ))
            .await
            .unwrap();
            if success {
                ws.send(Message::text(json!({"type":"response.completed","response":{"output":[],"usage":{"input_tokens":17,"output_tokens":9}}}).to_string())).await.unwrap();
            }
            drop(ws);
            assert!(
                tokio::time::timeout(std::time::Duration::from_millis(300), l.accept())
                    .await
                    .is_err()
            );
        });
        let r = client("")
            .unwrap()
            .post(&url)
            .bearer_auth("local")
            .json(&json!({"model":"m","input":"never-log-this","stream":true}))
            .send()
            .await
            .unwrap();
        let text = r.text().await.unwrap();
        assert!(text.contains("abc"), "{text}");
        if !success {
            let last = text
                .lines()
                .rev()
                .find_map(|line| line.strip_prefix("data: "))
                .unwrap();
            let failed: Value = serde_json::from_str(last).unwrap();
            assert_eq!(failed["response"]["id"], "resp_disconnect");
        }
        assert!(text.contains(if success {
            "response.completed"
        } else {
            "response.failed"
        }));
        worker.await.unwrap();
        let rows = records.lock().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].input, success.then_some(17));
        assert_eq!(rows[0].cached_input, None);
        assert!(!serde_json::to_string(&*rows)
            .unwrap()
            .contains("never-log-this"));
    }
}

#[tokio::test]
#[ignore = "requires a local Codex installation"]
async fn installed_codex_roundtrip() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (url, _, records) = server("test", format!("http://{}", l.local_addr().unwrap())).await;
    let worker = tokio::spawn(async move {
        let mut ws = accept_async(l.accept().await.unwrap().0).await.unwrap();
        let v: Value =
            serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
        assert_eq!(v["type"], "response.create");
        assert_eq!(v["model"], "m");
        let msg = json!({"type":"message","id":"msg_1","role":"assistant","status":"completed","content":[{"type":"output_text","text":"SYNTHETIC_OK"}]});
        for event in [
            json!({"type":"response.created","response":{"id":"resp_1","output":[]}}),
            json!({"type":"response.output_item.done","output_index":0,"item":msg}),
            json!({"type":"response.completed","response":{"id":"resp_1","status":"completed","output":[msg],
                "usage":{"input_tokens":2000,"input_tokens_details":{"cached_tokens":1500},"output_tokens":4,"total_tokens":2004}}}),
        ] {
            ws.send(Message::text(event.to_string())).await.unwrap()
        }
        assert!(v["prompt_cache_key"]
            .as_str()
            .is_some_and(|key| key.starts_with("bps-")));
    });
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("config.toml"),
        format!(
            r#"model_provider="smarter_gpt"
model="m"
[model_providers.smarter_gpt]
name="Smarter GPT"
wire_api="responses"
env_key="SMARTER_GPT_API_KEY"
base_url="{}"
request_max_retries=0
stream_max_retries=0
"#,
            url.trim_end_matches("/responses")
        ),
    )
    .unwrap();
    let mut cmd = tokio::process::Command::new("codex");
    cmd.current_dir(dir.path()).env_clear().kill_on_drop(true);
    for name in [
        "PATH",
        "SystemRoot",
        "TEMP",
        "TMP",
        "LOCALAPPDATA",
        "APPDATA",
        "COMSPEC",
        "PATHEXT",
        "USERPROFILE",
    ] {
        if let Some(v) = std::env::var_os(name) {
            cmd.env(name, v);
        }
    }
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        cmd.env("CODEX_HOME", dir.path())
            .env("SMARTER_GPT_API_KEY", "test")
            .args([
                "exec",
                "--skip-git-repo-check",
                "--ephemeral",
                "--sandbox",
                "read-only",
                "OK",
            ])
            .output(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(String::from_utf8_lossy(&result.stdout).contains("SYNTHETIC_OK"));
    worker.await.unwrap();
    let rows = records.lock().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].input, rows[0].cached_input),
        (Some(2000), Some(1500))
    );
}

#[tokio::test]
async fn stop_while_streaming() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (url, cancel, records) = server("", format!("http://{}", l.local_addr().unwrap())).await;
    let worker = tokio::spawn(async move {
        let mut ws = accept_async(l.accept().await.unwrap().0).await.unwrap();
        assert!(ws.next().await.unwrap().is_ok());
        ws.send(Message::text(
            json!({"type":"response.output_text.delta","delta":"first"}).to_string(),
        ))
        .await
        .unwrap();
        let _ = tokio::time::timeout(std::time::Duration::from_secs(3), ws.next())
            .await
            .unwrap();
    });
    let mut res = client("")
        .unwrap()
        .post(&url)
        .json(&json!({"model":"m","input":"stop","stream":true}))
        .send()
        .await
        .unwrap();
    let chunk = res.chunk().await.unwrap().unwrap();
    assert!(String::from_utf8_lossy(&chunk).contains("first"));
    cancel.cancel();
    worker.await.unwrap();
    let rows = records.lock().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].outcome, "cancelled")
}

#[test]
fn unknown_tools_and_incomplete_history_are_not_forwarded() {
    let mut q = prepare(&json!({"input":"ok"}), "m", "medium").unwrap();
    assert!(q
        .translate(json!({"type":"response.output_item.added","item":{"type":"web_search_call"}}))
        .is_err());
    assert!(prepare(
        &json!({"input":[{"type":"function_call_output","call_id":"c","output":"x"}]}),
        "m",
        "medium"
    )
    .is_err());
    assert!(prepare(&json!({"input":"hi","stream":"false"}), "m", "medium").is_err());
}
#[test]
fn independent_history_and_https_images() {
    let input = json!({"input":[{"role":"user","content":[{"type":"input_image","image_url":"https://example.org/image.png"}]},
 {"type":"custom_tool_call","call_id":"abc","namespace":"functions","name":"do","input":"hello"},
 {"type":"custom_tool_call_output","call_id":"abc","output":"ok"}],"reasoning":{"effort":"max"}});
    let a = prepare(&input, "gpt-6.2-sol", "low").unwrap();
    let b = prepare(&input, "gpt-6.2-sol", "low").unwrap();
    assert_ne!(a.body["metadata"]["task_id"], b.body["metadata"]["task_id"]);
    assert_eq!(a.body["reasoning_effort"], "max");
    assert_eq!(a.body["input"][2]["name"], "run_officejs");
    assert_eq!(a.body["input"][3]["type"], "function_call_output")
}
