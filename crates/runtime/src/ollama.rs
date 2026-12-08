use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use agent_framework_core::client::{ChatClient, ChatStream};
use agent_framework_core::error::{Error, Result};
use agent_framework_core::types::{
    ChatOptions, ChatResponse, ChatResponseUpdate, Content, FinishReason, FunctionArguments,
    FunctionCallContent, Message, Role, TextReasoningContent, ToolMode, UsageContent, UsageDetails,
};
use futures::{StreamExt, TryStreamExt};
use reqwest::header::HeaderMap;
use serde_json::{json, Map, Value};

mod structured_turn;
use structured_turn::StructuredTurn;

pub(crate) const STRUCTURED_TOOL_RECOVERY_OPTION: &str = "codypendent_structured_tool_recovery";

pub(crate) fn supports_structured_tool_recovery(model: &str) -> bool {
    let name = model.rsplit('/').next().unwrap_or(model);
    name == "qwen3.5:2b" || name.starts_with("qwen3.5:2b-")
}

const LINE_BYTES: usize = 1024 * 1024;
const RESPONSE_BYTES: usize = 16 * 1024 * 1024;
const LOCAL_READ_TIMEOUT: Duration = Duration::from_secs(180);

pub(crate) use crate::model_context::is_local_ollama;

pub(crate) struct OllamaChatClient {
    http: reqwest::Client,
    endpoint: String,
    model: String,
    context_tokens: Option<u64>,
    headers: HeaderMap,
    query: Vec<(String, String)>,
    secrets: Vec<String>,
}

impl OllamaChatClient {
    pub(crate) fn new(
        endpoint: &str,
        model: &str,
        context_tokens: Option<u64>,
        headers: HeaderMap,
        query: Vec<(String, String)>,
    ) -> Result<Self> {
        if !is_local_ollama(Some("ollama"), endpoint, model) {
            return Err(Error::service_invalid_request(
                "native Ollama requires a local model endpoint",
            ));
        }
        let endpoint = endpoint.trim_end_matches('/');
        let endpoint = endpoint.strip_suffix("/v1").unwrap_or(endpoint);
        let mut secrets: Vec<String> = headers
            .values()
            .filter(|value| value.is_sensitive())
            .filter_map(|value| value.to_str().ok().map(str::to_owned))
            .collect();
        secrets.extend(query.iter().map(|(_, value)| value.clone()));
        secrets.extend(
            secrets
                .clone()
                .into_iter()
                .filter_map(|value| value.strip_prefix("Bearer ").map(str::to_owned)),
        );
        secrets.retain(|value| !value.is_empty());
        secrets.sort_by_key(|value| std::cmp::Reverse(value.len()));
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(LOCAL_READ_TIMEOUT)
            .build()
            .map_err(|_| Error::service("could not initialize local Ollama transport"))?;
        Ok(Self {
            http,
            endpoint: format!("{endpoint}/api/chat"),
            model: model.into(),
            context_tokens,
            headers,
            query,
            secrets,
        })
    }

    async fn post(&self, body: &Value) -> Result<reqwest::Response> {
        let response = self
            .http
            .post(&self.endpoint)
            .headers(self.headers.clone())
            .query(&self.query)
            .json(body)
            .send()
            .await
            .map_err(|error| transport_error(error, "request"))?;
        if !response.status().is_success() {
            let status = response.status().as_u16();
            let bytes = response
                .bytes_stream()
                .map_err(|error| transport_error(error, "error response"))
                .try_fold(Vec::new(), |mut output, bytes| async move {
                    if output.len() + bytes.len() > LINE_BYTES {
                        return Err(Error::service("local Ollama error response exceeds limit"));
                    }
                    output.extend_from_slice(&bytes);
                    Ok(output)
                })
                .await?;
            return Err(Error::service_status(
                status,
                redact(&String::from_utf8_lossy(&bytes), &self.secrets),
                None,
            ));
        }
        Ok(response)
    }
}

fn transport_error(error: reqwest::Error, phase: &str) -> Error {
    let reason = if error.is_timeout() {
        "timed out while waiting for provider data"
    } else if error.is_connect() {
        "connection error"
    } else {
        "transport error"
    };
    Error::service(format!("local Ollama {phase} failed: {reason}"))
}

fn redact(message: &str, secrets: &[String]) -> String {
    let mut text = message.to_string();
    for secret in secrets {
        text = text.replace(secret, "<redacted>");
    }
    text.chars().take(1024).collect()
}

fn native_tool_call(call: &Value, names: &mut HashMap<String, String>) -> Result<Value> {
    let id = call["id"]
        .as_str()
        .ok_or_else(|| Error::service_invalid_request("tool history is missing a call ID"))?;
    let name = call["function"]["name"]
        .as_str()
        .ok_or_else(|| Error::service_invalid_request("tool history is missing a function name"))?;
    let arguments = call["function"]["arguments"]
        .as_str()
        .ok_or_else(|| Error::service_invalid_request("tool history is missing JSON arguments"))?;
    let arguments: Value = serde_json::from_str(arguments).map_err(|_| {
        Error::service_invalid_request("tool history contains invalid JSON arguments")
    })?;
    if !arguments.is_object() {
        return Err(Error::service_invalid_request(
            "Ollama tool arguments must be an object",
        ));
    }
    if names.get(id).is_some_and(|previous| previous != name) {
        return Err(Error::service_invalid_request(
            "tool history contains conflicting call IDs",
        ));
    }
    names.insert(id.into(), name.into());
    Ok(json!({"id":id,"function":{"name":name,"arguments":arguments}}))
}

fn native_content(content: &Value) -> Result<(String, Vec<String>)> {
    if let Some(text) = content.as_str() {
        return Ok((text.into(), Vec::new()));
    }
    if content.is_null() {
        return Ok((String::new(), Vec::new()));
    }
    let parts = content
        .as_array()
        .ok_or_else(|| Error::service_invalid_request("unsupported Ollama message content"))?;
    let mut text = String::new();
    let mut images = Vec::new();
    for part in parts {
        match part["type"].as_str() {
            Some("text") => text.push_str(part["text"].as_str().unwrap_or_default()),
            Some("image_url") => {
                let value = part["image_url"]["url"].as_str().unwrap_or_default();
                let (prefix, data) = value.split_once(',').ok_or_else(|| {
                    Error::service_invalid_request("Ollama images must be base64 data URIs")
                })?;
                if !prefix.starts_with("data:image/") || !prefix.ends_with(";base64") {
                    return Err(Error::service_invalid_request(
                        "Ollama images must be base64 data URIs",
                    ));
                }
                images.push(data.into());
            }
            _ => {
                return Err(Error::service_invalid_request(
                    "unsupported Ollama media type",
                ))
            }
        }
    }
    Ok((text, images))
}

fn native_message(
    message: Value,
    thinking: &str,
    names: &mut HashMap<String, String>,
) -> Result<Value> {
    let role = message["role"]
        .as_str()
        .ok_or_else(|| Error::service_invalid_request("message role is missing"))?;
    let (text, images) = native_content(&message["content"])?;
    let mut value = json!({"role":role,"content":text});
    if !thinking.is_empty() {
        value["thinking"] = json!(thinking);
    }
    if !images.is_empty() {
        value["images"] = json!(images);
    }
    if let Some(calls) = message["tool_calls"].as_array() {
        value["tool_calls"] = Value::Array(
            calls
                .iter()
                .map(|call| native_tool_call(call, names))
                .collect::<Result<_>>()?,
        );
    }
    if role == "tool" {
        let id = message["tool_call_id"]
            .as_str()
            .ok_or_else(|| Error::service_invalid_request("tool result has no call ID"))?;
        let name = names
            .get(id)
            .ok_or_else(|| Error::service_invalid_request("tool result has no matching call"))?;
        value["tool_name"] = json!(name);
        value["tool_call_id"] = json!(id);
    }
    Ok(value)
}

fn native_messages(messages: &[Message], instructions: Option<&str>) -> Result<Vec<Value>> {
    let mut output = Vec::new();
    let mut names = HashMap::new();
    if let Some(instructions) = instructions {
        output.push(json!({"role":"system","content":instructions}));
    }
    for message in messages {
        let thinking: String = message
            .contents
            .iter()
            .filter_map(|content| match content {
                Content::TextReasoning(reasoning) => Some(reasoning.text.as_str()),
                _ => None,
            })
            .collect();
        for converted in
            agent_framework_openai::convert::messages_to_openai(std::slice::from_ref(message))
        {
            output.push(native_message(converted, &thinking, &mut names)?);
        }
    }
    Ok(output)
}

fn native_options(options: &ChatOptions) -> Result<Value> {
    if options.logit_bias.is_some()
        || options.store.is_some()
        || options.user.is_some()
        || options.metadata.is_some()
        || options.conversation_id.is_some()
        || matches!(options.tool_choice, Some(ToolMode::Required(_)))
        || (options.allow_multiple_tool_calls == Some(false) && !options.tools.is_empty())
    {
        return Err(Error::service_invalid_request(
            "one or more chat options are unsupported by native Ollama",
        ));
    }
    let mut result = options
        .additional_properties
        .get("options")
        .cloned()
        .unwrap_or_else(|| json!({}));
    if !result.is_object() {
        return Err(Error::service_invalid_request(
            "Ollama options must be an object",
        ));
    }
    let mut converted = Map::new();
    agent_framework_openai::convert::apply_options(&mut converted, options);
    for (source, target) in [
        ("max_tokens", "num_predict"),
        ("temperature", "temperature"),
        ("top_p", "top_p"),
        ("frequency_penalty", "frequency_penalty"),
        ("presence_penalty", "presence_penalty"),
        ("seed", "seed"),
        ("stop", "stop"),
    ] {
        if let Some(value) = converted.get(source) {
            result[target] = value.clone();
        }
    }
    Ok(result)
}

fn native_tools(options: &ChatOptions) -> Result<Option<Value>> {
    if matches!(options.tool_choice, Some(ToolMode::None)) {
        return Ok(None);
    }
    if options
        .tools
        .iter()
        .any(|tool| !matches!(tool.kind, agent_framework_core::tools::ToolKind::Function))
    {
        return Err(Error::service_invalid_request(
            "native Ollama supports function tools only",
        ));
    }
    Ok(agent_framework_openai::convert::tools_to_openai(options).0)
}

fn native_format(options: &ChatOptions) -> Result<Option<Value>> {
    let Some(format) = &options.response_format else {
        return Ok(None);
    };
    let format = format.to_json();
    match format["type"].as_str() {
        Some("text") => Ok(None),
        Some("json_object") => Ok(Some(json!("json"))),
        Some("json_schema") => Ok(Some(format["json_schema"]["schema"].clone())),
        _ => Err(Error::service_invalid_request(
            "unsupported Ollama response format",
        )),
    }
}

fn request_body(
    model: &str,
    context_tokens: Option<u64>,
    messages: &[Message],
    options: &ChatOptions,
) -> Result<Value> {
    let model = options.model.as_deref().unwrap_or(model);
    if model.ends_with(":cloud") {
        return Err(Error::service_invalid_request(
            "cloud Ollama models require the OpenAI transport",
        ));
    }
    let mut body = json!({"model":model,"messages":native_messages(messages, options.instructions.as_deref())?,"stream":true,"options":native_options(options)?});
    if let Some(context_tokens) = context_tokens {
        body["options"]["num_ctx"] = json!(context_tokens);
    }
    if let Some(tools) = native_tools(options)? {
        body["tools"] = tools;
    }
    if let Some(format) = native_format(options)? {
        body["format"] = format;
    }
    for (key, value) in &options.additional_properties {
        match key.as_str() {
            "options" => {}
            "think" | "keep_alive" | "truncate" | "shift" => {
                body[key] = value.clone();
            }
            _ => {
                return Err(Error::service_invalid_request(
                    "unsupported additional Ollama option",
                ))
            }
        }
    }
    Ok(body)
}

struct Decoder {
    structured: Option<StructuredTurn>,
    pending: Vec<u8>,
    total: usize,
    done: bool,
    tools: bool,
    reported_model: Option<String>,
    identity: uuid::Uuid,
    calls: u64,
    secrets: Vec<String>,
}

impl Decoder {
    fn new(secrets: Vec<String>) -> Self {
        Self {
            structured: None,
            pending: Vec::new(),
            total: 0,
            done: false,
            tools: false,
            reported_model: None,
            identity: uuid::Uuid::now_v7(),
            calls: 0,
            secrets,
        }
    }

    fn push(&mut self, bytes: &[u8], eof: bool) -> Result<Vec<ChatResponseUpdate>> {
        self.total = self.total.saturating_add(bytes.len());
        if self.total > RESPONSE_BYTES {
            return Err(Error::service("local Ollama stream exceeds limit"));
        }
        let mut updates = Vec::new();
        for part in bytes.split_inclusive(|byte| *byte == b'\n') {
            if self.pending.len().saturating_add(part.len()) > LINE_BYTES {
                return Err(Error::service("local Ollama frame exceeds limit"));
            }
            self.pending.extend_from_slice(part);
            if part.last() == Some(&b'\n') {
                self.flush(&mut updates)?;
            }
            if self.done {
                break;
            }
        }
        if eof && !self.pending.is_empty() {
            self.flush(&mut updates)?;
        }
        if eof && !self.done {
            return Err(Error::service(
                "local Ollama stream ended before completion",
            ));
        }
        Ok(updates)
    }

    fn flush(&mut self, output: &mut Vec<ChatResponseUpdate>) -> Result<()> {
        let line = std::mem::take(&mut self.pending);
        if line.iter().all(u8::is_ascii_whitespace) {
            return Ok(());
        }
        let value: Value = serde_json::from_slice(&line)
            .map_err(|_| Error::service("invalid local Ollama stream JSON"))?;
        output.push(self.normalize(value)?);
        Ok(())
    }

    fn normalize(&mut self, value: Value) -> Result<ChatResponseUpdate> {
        if let Some(error) = value.get("error") {
            return Err(Error::service(format!(
                "local Ollama error: {}",
                redact(error.as_str().unwrap_or("provider error"), &self.secrets)
            )));
        }
        if let Some(model) = value["model"]
            .as_str()
            .filter(|model| !model.trim().is_empty())
        {
            self.reported_model = Some(model.into());
        }
        let mut update = ChatResponseUpdate {
            role: Some(Role::assistant()),
            model: self.reported_model.clone(),
            created_at: value["created_at"].as_str().map(str::to_owned),
            ..Default::default()
        };
        if let Some(structured) = &mut self.structured {
            append_thought(&mut update.contents, &value["message"]);
            if let Some(content) = structured.absorb(&value)? {
                self.tools = matches!(content, Content::FunctionCall(_));
                update.contents.push(content);
            }
        } else {
            append_text(&mut update.contents, &value["message"]);
            if let Some(calls) = value["message"]["tool_calls"].as_array() {
                self.tools |= !calls.is_empty();
                for call in calls {
                    update.contents.push(self.tool_call(call)?);
                }
            }
        }
        self.done = value["done"].as_bool().unwrap_or(false);
        if self.done {
            update.finish_reason = Some(if self.tools {
                FinishReason::tool_calls()
            } else {
                FinishReason::new(value["done_reason"].as_str().unwrap_or("stop"))
            });
            append_usage(&mut update.contents, &value);
        }
        Ok(update)
    }

    fn tool_call(&mut self, value: &Value) -> Result<Content> {
        let name = value["function"]["name"]
            .as_str()
            .filter(|name| !name.is_empty())
            .ok_or_else(|| Error::service("Ollama returned an unnamed tool call"))?;
        let arguments = value["function"]["arguments"]
            .as_object()
            .ok_or_else(|| Error::service("Ollama returned non-object tool arguments"))?;
        let id = value["id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                self.calls += 1;
                format!("ollama_{}_{}", self.identity, self.calls)
            });
        Ok(Content::FunctionCall(FunctionCallContent::new(
            id,
            name,
            Some(FunctionArguments::Object(
                arguments.clone().into_iter().collect(),
            )),
        )))
    }
}

fn append_text(contents: &mut Vec<Content>, message: &Value) {
    append_thought(contents, message);
    if let Some(text) = message["content"].as_str().filter(|text| !text.is_empty()) {
        contents.push(Content::text(text));
    }
}

fn append_thought(contents: &mut Vec<Content>, message: &Value) {
    if let Some(thinking) = message["thinking"].as_str().filter(|text| !text.is_empty()) {
        contents.push(Content::TextReasoning(TextReasoningContent {
            text: thinking.into(),
            ..Default::default()
        }));
    }
}

fn append_usage(contents: &mut Vec<Content>, value: &Value) {
    let input = value["prompt_eval_count"].as_u64();
    let output = value["eval_count"].as_u64();
    if input.is_some() || output.is_some() {
        contents.push(Content::Usage(UsageContent {
            details: UsageDetails {
                input_token_count: input,
                output_token_count: output,
                total_token_count: input
                    .zip(output)
                    .and_then(|(input, output)| input.checked_add(output)),
                ..Default::default()
            },
        }));
    }
}

#[async_trait::async_trait]
impl ChatClient for OllamaChatClient {
    async fn get_response(
        &self,
        messages: Vec<Message>,
        options: ChatOptions,
    ) -> Result<ChatResponse> {
        let mut stream = self.get_streaming_response(messages, options).await?;
        let mut response = ChatResponse::default();
        while let Some(update) = stream.next().await {
            response.absorb_update(update?);
        }
        response.finalize();
        Ok(response)
    }

    async fn get_streaming_response(
        &self,
        messages: Vec<Message>,
        mut options: ChatOptions,
    ) -> Result<ChatStream> {
        let recovery = options
            .additional_properties
            .remove(STRUCTURED_TOOL_RECOVERY_OPTION);
        let mut body = request_body(&self.model, self.context_tokens, &messages, &options)?;
        let mut decoder = Decoder::new(self.secrets.clone());
        if recovery.as_ref().and_then(Value::as_bool) == Some(true) {
            decoder.structured = StructuredTurn::configure(&mut body);
        }
        let response = self.post(&body).await?;
        let state = (
            response.bytes_stream(),
            decoder,
            VecDeque::<Result<ChatResponseUpdate>>::new(),
            false,
        );
        Ok(futures::stream::unfold(
            state,
            |(mut bytes, mut decoder, mut pending, mut ended)| async move {
                loop {
                    if let Some(update) = pending.pop_front() {
                        if update.is_err() {
                            ended = true;
                            pending.clear();
                        }
                        return Some((update, (bytes, decoder, pending, ended)));
                    }
                    if ended {
                        return None;
                    }
                    let result = match bytes.next().await {
                        Some(Ok(chunk)) => decoder.push(&chunk, false),
                        Some(Err(error)) => Err(transport_error(error, "stream")),
                        None => {
                            ended = true;
                            decoder.push(&[], true)
                        }
                    };
                    match result {
                        Ok(updates) => {
                            ended |= decoder.done;
                            pending.extend(updates.into_iter().map(Ok));
                        }
                        Err(error) => pending.push_back(Err(error)),
                    }
                }
            },
        )
        .boxed())
    }

    fn model(&self) -> Option<&str> {
        Some(&self.model)
    }
}

#[cfg(test)]
#[path = "ollama_tests.rs"]
mod tests;
