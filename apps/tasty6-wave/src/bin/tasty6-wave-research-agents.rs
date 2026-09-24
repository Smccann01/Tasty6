use anyhow::{Context, Result, bail};
use clap::Parser;
use reqwest::blocking::{Client, Response};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tasty6_wave::{
    PostSessionEvidence, RESEARCH_AGENT_AUTHORITY, ResearchAgentRole, ResearchFindingDraft,
    ResearchProgramDraft, materialize_research_program, research_finding_schema,
    research_program_schema, validate_post_session_evidence,
};

const RESPONSES_ENDPOINT: &str = "https://api.openai.com/v1/responses";
const MAXIMUM_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-wave-research-agents",
    about = "Run bounded post-session OpenAI analysts that can only propose replay experiments"
)]
struct Cli {
    evidence: PathBuf,
    #[arg(long, default_value = "gpt-6-astra")]
    model: String,
    #[arg(long)]
    output: PathBuf,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if cli.output.exists() {
        bail!("refusing to overwrite post-session research output")
    }
    if cli.model.trim().is_empty() {
        bail!("model must be non-empty")
    }
    let bytes = fs::read(&cli.evidence)
        .with_context(|| format!("read post-session evidence {}", cli.evidence.display()))?;
    if bytes.len() > MAXIMUM_BYTES {
        bail!("post-session evidence exceeds the bounded input size")
    }
    let evidence: PostSessionEvidence = serde_json::from_slice(&bytes)?;
    validate_post_session_evidence(&evidence)?;
    let api_key = std::env::var("OPENAI_API_KEY")
        .context("OPENAI_API_KEY is required for post-session research agents")?;
    if api_key.trim().is_empty() {
        bail!("OPENAI_API_KEY is empty")
    }
    let client = Client::builder().timeout(Duration::from_secs(60)).build()?;
    let evidence_json = serde_json::to_string(&evidence)?;
    let mut findings = Vec::new();
    for role in [
        ResearchAgentRole::IgnitionAnalyst,
        ResearchAgentRole::ContractAnalyst,
        ResearchAgentRole::ExitAnalyst,
    ] {
        let input = format!(
            "Analyze this immutable post-session Wave Trader evidence from the perspective of {}. Identify evidence for and against one testable hypothesis. Propose only a chronological replay/A-B experiment; do not recommend live changes. EVIDENCE: {evidence_json}",
            role_label(role)
        );
        let draft: ResearchFindingDraft = call_structured(
            &client,
            &api_key,
            &analyst_request(&cli.model, role, &input),
        )?;
        if draft.role != role {
            bail!("research analyst returned the wrong immutable role")
        }
        findings.push(draft);
    }
    let supervisor_input = serde_json::to_string(&json!({
        "evidenceVersion": evidence.evidence_version,
        "qualification": evidence.qualification,
        "analystFindings": findings,
    }))?;
    let program_draft: ResearchProgramDraft = call_structured(
        &client,
        &api_key,
        &supervisor_request(&cli.model, &supervisor_input),
    )?;
    let program = materialize_research_program(&evidence, findings, program_draft)?;
    write_new_json(&cli.output, &program)?;
    eprintln!("PASS: post-session research program written");
    eprintln!("AUTHORITY: {RESEARCH_AGENT_AUTHORITY}");
    Ok(())
}

fn analyst_request(model: &str, role: ResearchAgentRole, input: &str) -> Value {
    json!({
        "model": model,
        "instructions": format!("You are the Tasty6 {}. Use only the supplied immutable post-session evidence. You may state hypotheses and propose replay experiments. You have no configuration, promotion, execution, order, or risk authority. Preserve the requested role exactly and be explicit about contradictory evidence.", role_label(role)),
        "input": input,
        "store": false,
        "max_output_tokens": 1800,
        "text": {"format": research_finding_schema(role)}
    })
}

fn supervisor_request(model: &str, input: &str) -> Value {
    json!({
        "model": model,
        "instructions": "You are the Tasty6 post-session research supervisor. Synthesize the three bounded analyst findings into prioritized, single-component experiments. Every proposal must freeze the current control and require chronological replay/A-B qualification. Never mutate configuration, promote a component, recommend an order, or claim execution authority.",
        "input": input,
        "store": false,
        "max_output_tokens": 2600,
        "text": {"format": research_program_schema()}
    })
}

fn call_structured<T: DeserializeOwned>(
    client: &Client,
    api_key: &str,
    request: &Value,
) -> Result<T> {
    let response = client
        .post(RESPONSES_ENDPOINT)
        .bearer_auth(api_key)
        .json(request)
        .send()
        .context("send OpenAI post-session Responses API request")?;
    let response = decode_response(response)?;
    let output = output_text(&response)?;
    serde_json::from_str(&output).context("decode strict post-session structured output")
}

fn decode_response(response: Response) -> Result<Value> {
    let status = response.status();
    if response
        .content_length()
        .is_some_and(|length| length > MAXIMUM_BYTES as u64)
    {
        bail!("OpenAI response exceeds the maximum accepted size")
    }
    let bytes = response.bytes()?;
    if bytes.len() > MAXIMUM_BYTES {
        bail!("OpenAI response exceeds the maximum accepted size")
    }
    if !status.is_success() {
        let message = serde_json::from_slice::<Value>(&bytes)
            .ok()
            .and_then(|value| {
                value
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| "request rejected without a structured error".to_owned());
        bail!("OpenAI Responses API returned {status}: {message}")
    }
    serde_json::from_slice(&bytes).context("decode OpenAI Responses API response")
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
        .context("OpenAI response contains no output text")
}

const fn role_label(role: ResearchAgentRole) -> &'static str {
    match role {
        ResearchAgentRole::IgnitionAnalyst => "ignition analyst",
        ResearchAgentRole::ContractAnalyst => "contract analyst",
        ResearchAgentRole::ExitAnalyst => "exit analyst",
    }
}

fn write_new_json(path: &Path, value: &impl serde::Serialize) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    serde_json::to_writer_pretty(output, value)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_private_structured_and_have_no_tools() {
        let request = analyst_request("gpt-6-astra", ResearchAgentRole::ExitAnalyst, "evidence");
        assert_eq!(request.get("store"), Some(&Value::Bool(false)));
        assert_eq!(
            request.pointer("/text/format/strict"),
            Some(&Value::Bool(true))
        );
        assert!(request.get("tools").is_none());
    }
}
