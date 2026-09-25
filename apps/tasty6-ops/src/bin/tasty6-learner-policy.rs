use anyhow::{Context, Result, bail};
use chrono::{Datelike, Duration, NaiveDate, Utc, Weekday};
use clap::{Parser, Subcommand};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use tasty6_wave::{
    LearnerQualificationDisposition, TRADE_LEARNER_ACTIVATION_AUTHORITY,
    TRADE_LEARNER_ACTIVATION_SCHEMA_VERSION, TRADE_LEARNER_ACTIVATION_VERSION,
    TRADE_LEARNER_ARTIFACT_MARKER_VERSION, TradeLearnerActivation, TradeLearnerArtifactMarker,
    TradeLearnerPolicyRule, TradeMultiLearnerArtifact, activation_id,
    validate_trade_learner_activation,
};

const ARTIFACT_NAME: &str = "trade-multi-learner-shadow.json";
const ACTIVATION_NAME: &str = "trade-learner-activation.json";
const AUDIT_NAME: &str = "trade-learner-policy-audit.jsonl";

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-learner-policy",
    about = "Review, promote, and roll back qualified trade-learner safety rules"
)]
struct Arguments {
    #[arg(long, default_value = "data/learning")]
    learning_root: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Print the current evidence, qualifications, and active SIM-only rules.
    Status,
    /// Promote one chronologically-qualified recommendation for the next session.
    Promote {
        #[arg(long)]
        recommendation_id: String,
        #[arg(long)]
        reviewer: String,
        #[arg(long)]
        reason: String,
        #[arg(long)]
        effective_date: Option<NaiveDate>,
    },
    /// Supersede the active policy without one rule, or remove every active rule.
    Rollback {
        #[arg(long, conflicts_with = "all")]
        recommendation_id: Option<String>,
        #[arg(long, default_value_t = false)]
        all: bool,
        #[arg(long)]
        reviewer: String,
        #[arg(long)]
        reason: String,
        #[arg(long)]
        effective_date: Option<NaiveDate>,
    },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct StatusView<'a> {
    artifact: &'a TradeMultiLearnerArtifact,
    activation: Option<&'a TradeLearnerActivation>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AuditRecord<'a> {
    schema_version: u16,
    action: &'a str,
    recorded_at: chrono::DateTime<Utc>,
    reviewer: &'a str,
    reason: &'a str,
    recommendation_id: Option<&'a str>,
    prior_activation_id: Option<&'a str>,
    activation: &'a TradeLearnerActivation,
}

#[allow(clippy::too_many_lines)]
fn main() -> Result<()> {
    let arguments = Arguments::parse();
    let artifact_path = arguments.learning_root.join(ARTIFACT_NAME);
    let artifact_bytes = bounded_read(&artifact_path)?;
    let artifact: TradeMultiLearnerArtifact = serde_json::from_slice(&artifact_bytes)
        .with_context(|| format!("invalid learner artifact {}", artifact_path.display()))?;
    let artifact_sha = format!("{:x}", Sha256::digest(&artifact_bytes));
    let marker: TradeLearnerArtifactMarker = serde_json::from_slice(&bounded_read(
        &arguments
            .learning_root
            .join("trade-multi-learner-shadow.marker.json"),
    )?)
    .context("invalid learner artifact marker")?;
    if marker.schema_version != 1
        || marker.marker_version != TRADE_LEARNER_ARTIFACT_MARKER_VERSION
        || marker.artifact_sha256 != artifact_sha
        || marker.learner_version != artifact.learner_version
        || marker.authority != artifact.authority
        || marker.generated_at != artifact.generated_at
        || marker.trained_through != artifact.trained_through
        || marker.episode_count != artifact.episode_count
    {
        bail!("learner artifact marker does not match the current artifact")
    }
    let activation_path = arguments.learning_root.join(ACTIVATION_NAME);
    let current = load_activation(&activation_path)?;

    match arguments.command {
        Command::Status => {
            println!(
                "{}",
                serde_json::to_string_pretty(&StatusView {
                    artifact: &artifact,
                    activation: current.as_ref(),
                })?
            );
        }
        Command::Promote {
            recommendation_id,
            reviewer,
            reason,
            effective_date,
        } => {
            validate_review(&reviewer, &reason)?;
            let recommendation = artifact
                .recommendations
                .iter()
                .find(|item| item.recommendation_id == recommendation_id)
                .context("recommendation is not present in the current learner artifact")?;
            if !recommendation.activation_eligible
                || recommendation.qualification.disposition
                    != LearnerQualificationDisposition::QualifiedForReview
            {
                bail!("recommendation is not qualified for governed activation")
            }
            let mut rules = current
                .as_ref()
                .map(|activation| activation.rules.clone())
                .unwrap_or_default();
            if rules
                .iter()
                .any(|rule| rule.recommendation_id == recommendation_id)
            {
                bail!("recommendation is already active")
            }
            rules.push(TradeLearnerPolicyRule {
                recommendation_id: recommendation.recommendation_id.clone(),
                learner: recommendation.learner,
                segment: recommendation.segment.clone(),
                action: recommendation.action,
            });
            rules.sort_by(|left, right| left.recommendation_id.cmp(&right.recommendation_id));
            let effective = resolve_effective_date(effective_date, artifact.trained_through)?;
            let activation = build_activation(
                artifact_sha,
                artifact.trained_through,
                effective,
                reviewer.clone(),
                reason.clone(),
                rules,
            );
            publish(
                &arguments.learning_root,
                &activation_path,
                &activation,
                &AuditRecord {
                    schema_version: 1,
                    action: "PROMOTE",
                    recorded_at: Utc::now(),
                    reviewer: &reviewer,
                    reason: &reason,
                    recommendation_id: Some(&recommendation_id),
                    prior_activation_id: current.as_ref().map(|value| value.activation_id.as_str()),
                    activation: &activation,
                },
            )?;
            println!(
                "LEARNER_POLICY_PROMOTED activation={} effective={} rules={}",
                activation.activation_id,
                activation.effective_trading_date,
                activation.rules.len()
            );
        }
        Command::Rollback {
            recommendation_id,
            all,
            reviewer,
            reason,
            effective_date,
        } => {
            validate_review(&reviewer, &reason)?;
            if !all && recommendation_id.is_none() {
                bail!("rollback requires --recommendation-id or --all")
            }
            let prior = current.context("there is no active learner policy to roll back")?;
            let mut rules = prior.rules.clone();
            if all {
                rules.clear();
            } else if let Some(id) = recommendation_id.as_deref() {
                let before = rules.len();
                rules.retain(|rule| rule.recommendation_id != id);
                if before == rules.len() {
                    bail!("recommendation is not active")
                }
            }
            let effective = resolve_effective_date(effective_date, artifact.trained_through)?;
            let activation = build_activation(
                artifact_sha,
                artifact.trained_through,
                effective,
                reviewer.clone(),
                reason.clone(),
                rules,
            );
            publish(
                &arguments.learning_root,
                &activation_path,
                &activation,
                &AuditRecord {
                    schema_version: 1,
                    action: "ROLLBACK",
                    recorded_at: Utc::now(),
                    reviewer: &reviewer,
                    reason: &reason,
                    recommendation_id: recommendation_id.as_deref(),
                    prior_activation_id: Some(&prior.activation_id),
                    activation: &activation,
                },
            )?;
            println!(
                "LEARNER_POLICY_ROLLED_BACK activation={} effective={} rules={}",
                activation.activation_id,
                activation.effective_trading_date,
                activation.rules.len()
            );
        }
    }
    Ok(())
}

fn build_activation(
    source_artifact_sha256: String,
    trained_through: NaiveDate,
    effective_trading_date: NaiveDate,
    reviewer: String,
    reason: String,
    rules: Vec<TradeLearnerPolicyRule>,
) -> TradeLearnerActivation {
    let activated_at = Utc::now();
    let activation_id = activation_id(
        &source_artifact_sha256,
        trained_through,
        effective_trading_date,
        activated_at,
        &rules,
    );
    TradeLearnerActivation {
        schema_version: TRADE_LEARNER_ACTIVATION_SCHEMA_VERSION,
        activation_version: TRADE_LEARNER_ACTIVATION_VERSION.to_owned(),
        activation_id,
        source_artifact_sha256,
        trained_through,
        effective_trading_date,
        activated_at,
        reviewer,
        reason,
        rules,
        execution_scope: "SIM_SELECTION_BLOCK_ONLY".to_owned(),
        authority: TRADE_LEARNER_ACTIVATION_AUTHORITY.to_owned(),
    }
}

fn resolve_effective_date(
    requested: Option<NaiveDate>,
    trained_through: NaiveDate,
) -> Result<NaiveDate> {
    let earliest = next_weekday(Utc::now().date_naive().max(trained_through) + Duration::days(1));
    let effective = requested.unwrap_or(earliest);
    if effective < earliest || matches!(effective.weekday(), Weekday::Sat | Weekday::Sun) {
        bail!("effective date must be a future weekday no earlier than {earliest}")
    }
    Ok(effective)
}

fn next_weekday(mut date: NaiveDate) -> NaiveDate {
    while matches!(date.weekday(), Weekday::Sat | Weekday::Sun) {
        date += Duration::days(1);
    }
    date
}

fn validate_review(reviewer: &str, reason: &str) -> Result<()> {
    if reviewer.trim().len() < 2 || !(4..=500).contains(&reason.trim().len()) {
        bail!("reviewer must be named and reason must contain 4–500 characters")
    }
    Ok(())
}

fn load_activation(path: &Path) -> Result<Option<TradeLearnerActivation>> {
    if !path.is_file() {
        return Ok(None);
    }
    let activation: TradeLearnerActivation = serde_json::from_slice(&bounded_read(path)?)
        .with_context(|| format!("invalid learner activation {}", path.display()))?;
    validate_trade_learner_activation(&activation)?;
    Ok(Some(activation))
}

fn bounded_read(path: &Path) -> Result<Vec<u8>> {
    let metadata = fs::metadata(path)
        .with_context(|| format!("required bounded file {} is unavailable", path.display()))?;
    if !metadata.is_file() || metadata.len() > 16 * 1024 * 1024 {
        bail!("{} is not a bounded regular file", path.display())
    }
    fs::read(path).with_context(|| format!("could not read {}", path.display()))
}

fn publish(
    learning_root: &Path,
    activation_path: &Path,
    activation: &TradeLearnerActivation,
    audit: &AuditRecord<'_>,
) -> Result<()> {
    validate_trade_learner_activation(activation)?;
    fs::create_dir_all(learning_root)?;
    let bytes = serde_json::to_vec_pretty(activation)?;
    let partial = activation_path.with_extension("partial");
    fs::write(&partial, bytes)?;
    fs::rename(&partial, activation_path)?;
    let mut audit_file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(learning_root.join(AUDIT_NAME))?;
    serde_json::to_writer(&mut audit_file, &audit)?;
    audit_file.write_all(b"\n")?;
    audit_file.sync_all()?;
    Ok(())
}
