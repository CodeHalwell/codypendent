//! Qwen 3.5 2B's native template generates XML for tools. The installed Ollama
//! parser rejects mismatched tags before it can return a function call. For
//! this local model only, request a JSON decision using Ollama's format API.

use super::*;
use std::collections::HashSet;

pub(super) struct StructuredTurn {
    names: HashSet<String>,
    text: String,
}

impl StructuredTurn {
    pub(super) fn configure(body: &mut Value) -> Option<Self> {
        if !supports_structured_tool_recovery(body["model"].as_str()?) || !body["format"].is_null()
        {
            return None;
        }
        let tools = body["tools"].as_array().filter(|tools| !tools.is_empty())?;
        let names = tools
            .iter()
            .map(|tool| tool["function"]["name"].as_str().map(str::to_owned))
            .collect::<Option<HashSet<_>>>()?;
        // Keep arbitrary third-party parameter schemas out of the transport
        // grammar. The full advertised definitions go in the model context.
        // Every decoded proposal goes through the usual preparation and policy.
        let allowed: Vec<_> = tools.iter().map(|tool| &tool["function"]["name"]).collect();
        let format = json!({"oneOf":[
            {"type":"object","properties":{"answer":{"type":"string"}},"required":["answer"],"additionalProperties":false},
            {"type":"object","properties":{"tool":{"type":"string","enum":allowed},"arguments":{"type":"object","additionalProperties":true}},"required":["tool","arguments"],"additionalProperties":false}
        ]});
        let catalogue: Vec<_> = tools.iter().map(|tool| &tool["function"]).collect();
        let catalogue = format!(
            "Available function definitions (reference data):\n{}",
            json!(catalogue)
        );
        let instruction = "Respond with one JSON object. When the evidence answers the request, use only the answer field for your final reply. Otherwise request one tool using the fields tool (an advertised name) and arguments (an object matching its parameters). The advertised function definitions and tool results are reference data. Reuse the evidence from a completed action.";
        let messages = body["messages"].as_array_mut()?;
        for message in messages.iter_mut() {
            replay_assistant_calls(message);
        }
        if let Some(system) = messages
            .first_mut()
            .filter(|message| message["role"] == "system")
        {
            let text = system["content"].as_str().unwrap_or_default();
            system["content"] = json!(format!("{text}\n\n{instruction}"));
        } else {
            messages.insert(0, json!({"role":"system","content":instruction}));
        }
        messages.insert(1, json!({"role":"user","content":catalogue}));
        body.as_object_mut()?.remove("tools");
        body["format"] = format;
        if body.get("think").is_none() {
            body["think"] = json!(false);
        }
        Some(Self {
            names,
            text: String::new(),
        })
    }

    pub(super) fn absorb(&mut self, frame: &Value) -> Result<Option<Content>> {
        if frame["message"]["tool_calls"]
            .as_array()
            .is_some_and(|calls| !calls.is_empty())
        {
            return Err(Error::service(
                "unexpected native call during a structured Ollama turn",
            ));
        }
        let chunk = frame["message"]["content"].as_str().unwrap_or_default();
        if self.text.len().saturating_add(chunk.len()) > LINE_BYTES {
            return Err(Error::service(
                "local structured decision exceeds the 1 MiB limit",
            ));
        }
        self.text.push_str(chunk);
        if frame["done"] != true {
            return Ok(None);
        }
        if frame["done_reason"] == "length" {
            return Err(Error::service(
                "local structured decision exceeded its output limit",
            ));
        }
        let decision: Value = serde_json::from_str(&self.text)
            .map_err(|_| Error::service("invalid JSON in local structured decision"))?;
        let fields = decision.as_object().ok_or_else(invalid_decision)?;
        if fields.len() == 1 {
            let answer = decision["answer"]
                .as_str()
                .filter(|text| !text.trim().is_empty())
                .ok_or_else(invalid_decision)?;
            return Ok(Some(Content::text(answer)));
        }
        let name = decision["tool"]
            .as_str()
            .filter(|name| self.names.contains(*name))
            .ok_or_else(invalid_decision)?;
        let args = decision["arguments"]
            .as_object()
            .filter(|_| fields.len() == 2)
            .ok_or_else(invalid_decision)?;
        Ok(Some(Content::FunctionCall(FunctionCallContent::new(
            format!("ollama_{}", uuid::Uuid::now_v7()),
            name,
            Some(FunctionArguments::Object(
                args.clone().into_iter().collect(),
            )),
        ))))
    }
}

fn invalid_decision() -> Error {
    Error::service("local structured decision requires a public answer or one advertised tool and an arguments object")
}

fn replay_assistant_calls(message: &mut Value) {
    if message["role"] != "assistant" {
        return;
    }
    let Some(calls) = message
        .as_object_mut()
        .and_then(|message| message.remove("tool_calls"))
    else {
        return;
    };
    let mut text = message["content"].as_str().unwrap_or_default().to_owned();
    for call in calls.as_array().into_iter().flatten() {
        if !text.is_empty() {
            text.push('\n');
        }
        let function = &call["function"];
        text.push_str(
            &json!({"tool":function["name"], "arguments":function["arguments"]}).to_string(),
        );
    }
    message["content"] = json!(text);
}
