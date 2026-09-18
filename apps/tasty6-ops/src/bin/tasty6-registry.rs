use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use clap::{Parser, Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use tasty6_core::ValidatedSetupId;
use tasty6_platform::{
    PromotionPolicy, RegistryAction, RegistryActionKind, ValidatedSetup, active_setups,
    append_registry_action, assess_promotion, read_registry,
};

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-registry",
    about = "Immutable Build 11 validated-setup registry"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Validate one immutable setup against a frozen promotion policy without publishing it.
    Validate {
        setup: PathBuf,
        #[arg(long)]
        policy: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    Publish {
        registry: PathBuf,
        setup: PathBuf,
        #[arg(long)]
        policy: PathBuf,
        #[arg(long)]
        reason: String,
    },
    Transition {
        registry: PathBuf,
        #[arg(long)]
        setup_id: String,
        #[arg(long)]
        setup_version: u32,
        #[arg(long, value_enum)]
        action: ActionArgument,
        #[arg(long)]
        reason: String,
    },
    Inspect {
        registry: PathBuf,
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        at: Option<DateTime<Utc>>,
    },
    /// Rebuild the active-set projection exclusively from the append-only registry log.
    Rebuild {
        registry: PathBuf,
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        at: Option<DateTime<Utc>>,
    },
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum ActionArgument {
    Review,
    Expire,
    Retire,
}

#[derive(Deserialize, Serialize)]
struct Inspection {
    schema_version: u16,
    action_count: u64,
    active_setups: Vec<ValidatedSetup>,
    actions: Vec<RegistryAction>,
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Validate {
            setup,
            policy,
            output,
        } => {
            if output.exists() {
                bail!("refusing to overwrite setup validation report")
            }
            let setup: ValidatedSetup = serde_json::from_slice(&fs::read(&setup)?)?;
            let policy: PromotionPolicy = serde_json::from_slice(&fs::read(&policy)?)?;
            assess_promotion(&setup, &policy)?;
            atomic_write(
                &output,
                &serde_json::to_vec_pretty(&serde_json::json!({
                    "schema_version": 1,
                    "status": "VALIDATION_PASSED_NOT_PUBLISHED",
                    "setup_id": setup.setup_id,
                    "setup_version": setup.setup_version,
                    "validation_policy_version": setup.validation_policy_version,
                    "evidence_bundle_id": setup.evidence_bundle_id,
                }))?,
            )?;
            println!("PASS: setup validates; registry remains unchanged");
        }
        Command::Publish {
            registry,
            setup,
            policy,
            reason,
        } => {
            let setup: ValidatedSetup = serde_json::from_slice(&fs::read(&setup)?)?;
            let policy: PromotionPolicy = serde_json::from_slice(&fs::read(&policy)?)?;
            assess_promotion(&setup, &policy)?;
            let action = RegistryAction {
                action_id: action_id(setup.setup_id, setup.setup_version, "PUBLISHED"),
                setup_id: setup.setup_id,
                setup_version: setup.setup_version,
                action: RegistryActionKind::Published,
                occurred_at: Utc::now(),
                reason,
                setup: Some(setup),
            };
            append_registry_action(&registry, &action)?;
            println!("PASS: immutable setup version published");
        }
        Command::Transition {
            registry,
            setup_id,
            setup_version,
            action,
            reason,
        } => {
            let id = uuid_from_text(&setup_id)?;
            let kind = match action {
                ActionArgument::Review => RegistryActionKind::ReviewRequested,
                ActionArgument::Expire => RegistryActionKind::Expired,
                ActionArgument::Retire => RegistryActionKind::Retired,
            };
            let event = RegistryAction {
                action_id: action_id(id, setup_version, &format!("{kind:?}")),
                setup_id: id,
                setup_version,
                action: kind,
                occurred_at: Utc::now(),
                reason,
                setup: None,
            };
            append_registry_action(&registry, &event)?;
            println!("PASS: immutable registry transition appended");
        }
        Command::Inspect {
            registry,
            output,
            at,
        } => inspect_registry(&registry, &output, at, "registry inspection")?,
        Command::Rebuild {
            registry,
            output,
            at,
        } => {
            inspect_registry(&registry, &output, at, "registry rebuild")?;
            let replayed = read_registry(&registry)?;
            let rebuilt: Inspection = serde_json::from_slice(&fs::read(&output)?)?;
            if rebuilt.action_count != u64::try_from(replayed.len()).unwrap_or(u64::MAX) {
                bail!("rebuilt registry action count diverged")
            }
            println!("PASS: registry rebuilt from immutable actions");
        }
    }
    Ok(())
}

fn inspect_registry(
    registry: &Path,
    output: &Path,
    at: Option<DateTime<Utc>>,
    label: &str,
) -> Result<()> {
    if output.exists() {
        bail!("refusing to overwrite {label}")
    }
    let actions = read_registry(registry)?;
    let active = active_setups(&actions, at.unwrap_or_else(Utc::now));
    let report = Inspection {
        schema_version: 1,
        action_count: u64::try_from(actions.len()).unwrap_or(u64::MAX),
        active_setups: active,
        actions,
    };
    atomic_write(output, &serde_json::to_vec_pretty(&report)?)?;
    if label == "registry inspection" {
        println!("PASS: registry inspection written");
    }
    Ok(())
}

fn uuid_from_text(value: &str) -> Result<ValidatedSetupId> {
    let value = uuid::Uuid::parse_str(value).context("invalid setup UUID")?;
    Ok(ValidatedSetupId::from_uuid(value))
}

fn action_id(setup_id: ValidatedSetupId, version: u32, kind: &str) -> String {
    format!("{setup_id}/{version}/{kind}/{}", Utc::now().to_rfc3339())
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("output path has no parent")?;
    fs::create_dir_all(parent)?;
    let partial = path.with_extension("partial");
    fs::write(&partial, bytes)?;
    fs::rename(partial, path)?;
    Ok(())
}
