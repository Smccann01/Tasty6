use anyhow::{Context, Result, bail};
use clap::Parser;
use reqwest::blocking::{Client, Response};
use serde::Deserialize;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tasty6_wave::{
    TACTICAL_AUTHORITY, TacticalAssessmentDraft, TacticalEvidenceSet, TacticalToolRegistry,
    materialize_tactical_assessment, tactical_assessment_schema,
};

const RESPONSES_ENDPOINT: &str = "https://api.openai.com/v1/responses";
const MAXIMUM_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-wave-tactical",
    about = "Run bounded OpenAI tactical shadow analysis over published Wave Trader evidence"
)]
struct Cli {
    /// JSON file containing one bounded `TacticalEvidenceSet`.
    evidence: PathBuf,
    /// Exact underlying symbol to assess.
    #[arg(long)]
    symbol: String,
    /// Model identifier used for shadow interpretation.
    #[arg(long, default_value = "gpt-6-astra")]
    model: String,
    /// Output file. Existing files are never overwritten.
    #[arg(long)]
    output: PathBuf,
    /// Maximum number of read-only tool-call rounds.
    #[arg(long, default_value_t = 6, value_parser = clap::value_parser!(u8).range(1..=10))]
    maximum_tool_rounds: u8,
}

#[derive(Debug, Deserialize)]
struct ToolArguments {
    symbol: String,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if cli.output.exists() {
        bail!("refusing to overwrite tactical assessment output")
    }
    if cli.model.trim().is_empty() || cli.symbol.trim().is_empty() {
        bail!("model and symbol must be non-empty")
    }
    let api_key = std::env::var("OPENAI_API_KEY")
        .context("OPENAI_API_KEY is required for tactical shadow analysis")?;
    if api_key.trim().is_empty() {
        bail!("OPENAI_API_KEY is empty")
    }
    let evidence: TacticalEvidenceSet = serde_json::from_slice(
        &fs::read(&cli.evidence)
            .with_context(|| format!("read evidence {}", cli.evidence.display()))?,
    )?;
    let registry = TacticalToolRegistry::new(evidence)?;
    let bundle = registry
        .bundle(&cli.symbol)
        .context("requested symbol is not present in the evidence set")?;
    let client = Client::builder().timeout(Duration::from_secs(45)).build()?;
    let mut input = json!(format!(
        "Assess the published Wave Trader evidence for {}. Use only the supplied read-only tools. Return the required tactical assessment draft. This is shadow context only and has no execution authority.",
        bundle.symbol
    ));
    let mut previous_response_id = None;
    for _ in 0..cli.maximum_tool_rounds {
        let body = response_request(&cli.model, &input, previous_response_id.as_deref());
        let response = client
            .post(RESPONSES_ENDPOINT)
            .bearer_auth(&api_key)
            .json(&body)
            .send()
            .context("send OpenAI Responses API request")?;
        let response = decode_response(response)?;
        let response_id = response
            .get("id")
            .and_then(Value::as_str)
            .context("OpenAI response is missing id")?
            .to_owned();
        let calls = function_calls(&response)?;
        if calls.is_empty() {
            let output_text = output_text(&response)?;
            let draft: TacticalAssessmentDraft = serde_json::from_str(&output_text)
                .context("decode strict tactical assessment draft")?;
            let assessment = materialize_tactical_assessment(bundle, draft)?;
            write_new_json(&cli.output, &assessment)?;
            eprintln!("PASS: tactical shadow assessment written");
            eprintln!("AUTHORITY: {TACTICAL_AUTHORITY}");
            return Ok(());
        }
        let outputs = calls
            .into_iter()
            .map(|call| {
                let arguments: ToolArguments = serde_json::from_str(&call.arguments)
                    .context("decode strict tactical tool arguments")?;
                if !arguments.symbol.eq_ignore_ascii_case(&bundle.symbol) {
                    bail!("model requested evidence outside the bound symbol")
                }
                let result = registry.execute(&call.name, &arguments.symbol)?;
                Ok(json!({
                    "type": "function_call_output",
                    "call_id": call.call_id,
                    "output": serde_json::to_string(&result)?
                }))
            })
            .collect::<Result<Vec<_>>>()?;
        input = Value::Array(outputs);
        previous_response_id = Some(response_id);
    }
    bail!("tactical assessment exceeded the bounded tool-call rounds")
}

fn response_request(model: &str, input: &Value, previous_response_id: Option<&str>) -> Value {
    let mut request = json!({
        "model": model,
        "instructions": "You are the Tasty6 tactical shadow analyst. Interpret only tool-returned causal evidence. Never recommend an order, alter a threshold, override risk, or claim execution authority. The detected_condition must exactly match the deterministic wave state. Produce concise reason codes and explicitly note contradictory evidence.",
        "input": input,
        "tools": TacticalToolRegistry::openai_tool_definitions(),
        "tool_choice": "auto",
        "parallel_tool_calls": false,
        "store": false,
        "max_output_tokens": 1800,
        "text": {"format": tactical_assessment_schema()}
    });
    if let Some(previous_response_id) = previous_response_id {
        request["previous_response_id"] = Value::String(previous_response_id.to_owned());
    }
    request
}

fn decode_response(response: Response) -> Result<Value> {
    let status = response.status();
    if response
        .content_length()
        .is_some_and(|length| length > MAXIMUM_RESPONSE_BYTES as u64)
    {
        bail!("OpenAI response exceeds the maximum accepted size")
    }
    let bytes = response.bytes()?;
    if bytes.len() > MAXIMUM_RESPONSE_BYTES {
        bail!("OpenAI response exceeds the maximum accepted size")
    }
    if !status.is_success() {
        let error = serde_json::from_slice::<Value>(&bytes)
            .ok()
            .and_then(|value| {
                value
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| "request rejected without a structured error".to_owned());
        bail!("OpenAI Responses API returned {status}: {error}")
    }
    serde_json::from_slice(&bytes).context("decode OpenAI Responses API response")
}

#[derive(Debug)]
struct FunctionCall {
    call_id: String,
    name: String,
    arguments: String,
}

fn function_calls(response: &Value) -> Result<Vec<FunctionCall>> {
    response
        .get("output")
        .and_then(Value::as_array)
        .context("OpenAI response is missing output")?
        .iter()
        .filter(|item| item.get("type").and_then(Value::as_str) == Some("function_call"))
        .map(|item| {
            Ok(FunctionCall {
                call_id: item
                    .get("call_id")
                    .and_then(Value::as_str)
                    .context("function call missing call_id")?
                    .to_owned(),
                name: item
                    .get("name")
                    .and_then(Value::as_str)
                    .context("function call missing name")?
                    .to_owned(),
                arguments: item
                    .get("arguments")
                    .and_then(Value::as_str)
                    .context("function call missing arguments")?
                    .to_owned(),
            })
        })
        .collect()
}

fn output_text(response: &Value) -> Result<String> {
    response
        .get("output")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|item| item.get("type").and_then(Value::as_str) == Some("message"))
        .filter_map(|item| item.get("content").and_then(Value::as_array))
        .flatten()
        .find(|content| content.get("type").and_then(Value::as_str) == Some("output_text"))
        .and_then(|content| content.get("text"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .context("OpenAI response contains neither tool calls nor output text")
}

fn write_new_json(path: &Path, value: &impl serde::Serialize) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    let mut output = options.open(path)?;
    serde_json::to_writer_pretty(&mut output, value)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_request_is_private_strict_and_serial() {
        let request = response_request("gpt-6-astra", &json!("assess AMD"), None);
        assert_eq!(request.get("store"), Some(&Value::Bool(false)));
        assert_eq!(
            request.get("parallel_tool_calls"),
            Some(&Value::Bool(false))
        );
        assert_eq!(
            request.pointer("/text/format/strict"),
            Some(&Value::Bool(true))
        );
    }

    #[test]
    fn parses_only_function_call_items() {
        let response = json!({
            "output": [
                {"type": "reasoning"},
                {"type": "function_call", "call_id": "call_1", "name": "get_wave_state", "arguments": "{\"symbol\":\"AMD\"}"}
            ]
        });
        let calls = function_calls(&response).unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "get_wave_state");
    }
}
