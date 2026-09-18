use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use clap::{Parser, Subcommand};
use std::fs;
use std::path::{Path, PathBuf};
use tasty6_core::{
    CURRENT_SCHEMA_VERSION, ConfigHash, DerivedOrigin, EventEnvelope, EventId, OperatingMode,
    OrderState, Origin, PermissionSet, SessionId, SystemConfig, hash_config,
    valid_order_transition,
};

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-validate",
    about = "Validate Tasty 6 Build 0A contracts"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    Verify {
        #[arg(long, default_value = ".")]
        workspace: PathBuf,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Verify { workspace } => verify(&workspace),
    }
}

fn verify(workspace: &Path) -> Result<()> {
    let mut checks = Vec::new();

    let config = SystemConfig::baseline(OperatingMode::Replay);
    config.validate().context("baseline configuration")?;
    checks.push("configuration schema and permission model");

    for mode in [
        OperatingMode::Replay,
        OperatingMode::Research,
        OperatingMode::Simulation,
        OperatingMode::Shadow,
        OperatingMode::LiveConfirmed,
        OperatingMode::LiveAutomated,
    ] {
        PermissionSet::baseline(mode)
            .validate()
            .with_context(|| format!("permissions for {mode:?}"))?;
    }
    checks.push("operating-mode capability constraints");

    let digest = hash_config(&config)?;
    let event = sample_event(digest);
    event.validate().context("sample envelope")?;
    let encoded = serde_json::to_vec(&event)?;
    let decoded: EventEnvelope = serde_json::from_slice(&encoded)?;
    if decoded != event {
        bail!("event round trip changed identity or payload");
    }
    checks.push("event serialization round trip");

    if !valid_order_transition(OrderState::Created, OrderState::Submitted)
        || valid_order_transition(OrderState::Filled, OrderState::Submitted)
    {
        bail!("order transition contract is invalid");
    }
    checks.push("order lifecycle transitions");

    let adr_dir = workspace.join("docs/adr");
    let adr_count = fs::read_dir(&adr_dir)
        .with_context(|| format!("read ADR directory {}", adr_dir.display()))?
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "md")
        })
        .count();
    if adr_count < 12 {
        bail!("expected at least 12 ADR files, found {adr_count}");
    }
    checks.push("required architecture decisions present");

    println!("Tasty 6 Build 0A validation: PASS");
    for check in checks {
        println!("  ✓ {check}");
    }
    Ok(())
}

fn sample_event(config_hash: ConfigHash) -> EventEnvelope {
    let event_id = EventId::derived("build-0a-validation-event");
    EventEnvelope {
        event_id,
        event_type: "BUILD_0A_VALIDATION".to_owned(),
        schema_version: CURRENT_SCHEMA_VERSION,
        session_id: SessionId::derived("build-0a-validation-session"),
        causation_id: None,
        correlation_id: event_id,
        origin: Origin::Derived(DerivedOrigin {
            producer_component: "tasty6-validate".to_owned(),
            producer_sequence: 1,
        }),
        decision_timestamp: DateTime::parse_from_rfc3339("2026-09-15T00:00:00.000000000Z")
            .expect("static timestamp")
            .with_timezone(&Utc),
        config_hash,
        code_version: env!("CARGO_PKG_VERSION").to_owned(),
        payload: serde_json::json!({"build": "0A"}),
    }
}
