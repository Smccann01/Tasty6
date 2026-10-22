use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use clap::Parser;
use journal::JournalReader;
use serde::Serialize;
use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use tasty6_core::EventId;
use tasty6_market::{RawCapture, normalize_dxlink_payload};

#[derive(Debug, Parser)]
#[command(name = "tasty6-session-audit")]
#[command(about = "Qualify raw/canonical recorder continuity and lineage")]
struct Arguments {
    #[arg(long)]
    raw: PathBuf,
    #[arg(long)]
    normalized: PathBuf,
    #[arg(long)]
    require_complete_session: bool,
    #[arg(long)]
    option_contract_limit: Option<usize>,
    #[arg(long)]
    report: Option<PathBuf>,
}

#[derive(Default)]
struct RawAudit {
    ids: HashSet<EventId>,
    count: usize,
    feed_frames: usize,
    feed_events: usize,
    malformed: usize,
    local_gaps: usize,
}

#[derive(Default)]
struct CanonicalAudit {
    count: usize,
    market_events: usize,
    orphaned: usize,
    integrity_summaries: usize,
    session_observed_first: Option<DateTime<Utc>>,
    session_observed_last: Option<DateTime<Utc>>,
    regular_open: Option<DateTime<Utc>>,
    regular_close: Option<DateTime<Utc>>,
    session_ids: BTreeSet<String>,
    config_hashes: BTreeSet<String>,
    code_versions: BTreeSet<String>,
    bounded_chain_observations: usize,
    selected_contract_counts: BTreeSet<usize>,
}

#[derive(Serialize)]
struct AcceptanceReport<'a> {
    schema_version: u16,
    generated_at: DateTime<Utc>,
    raw_path: &'a Path,
    normalized_path: &'a Path,
    require_complete_session: bool,
    option_contract_limit: Option<usize>,
    raw_records: usize,
    feed_frames: usize,
    feed_events: usize,
    local_gaps: usize,
    malformed: usize,
    canonical_records: usize,
    canonical_market_events: usize,
    orphaned: usize,
    integrity_reports: usize,
    session_observed_first: Option<DateTime<Utc>>,
    session_observed_last: Option<DateTime<Utc>>,
    regular_open: Option<DateTime<Utc>>,
    regular_close: Option<DateTime<Utc>>,
    complete_session: bool,
    provider_sequence: &'static str,
    session_ids: &'a BTreeSet<String>,
    config_hashes: &'a BTreeSet<String>,
    code_versions: &'a BTreeSet<String>,
    bounded_chain_observations: usize,
    selected_contract_counts: &'a BTreeSet<usize>,
    passed: bool,
    failure: Option<String>,
}

fn main() -> Result<()> {
    let arguments = Arguments::parse();
    let raw = audit_raw(&arguments.raw)?;
    let canonical = audit_canonical(&arguments.normalized, &raw.ids)?;
    print_audit(&raw, &canonical);
    let validation = validate(
        &raw,
        &canonical,
        arguments.require_complete_session,
        arguments.option_contract_limit,
    );
    if let Some(report_path) = &arguments.report {
        let report = AcceptanceReport {
            schema_version: 1,
            generated_at: Utc::now(),
            raw_path: &arguments.raw,
            normalized_path: &arguments.normalized,
            require_complete_session: arguments.require_complete_session,
            option_contract_limit: arguments.option_contract_limit,
            raw_records: raw.count,
            feed_frames: raw.feed_frames,
            feed_events: raw.feed_events,
            local_gaps: raw.local_gaps,
            malformed: raw.malformed,
            canonical_records: canonical.count,
            canonical_market_events: canonical.market_events,
            orphaned: canonical.orphaned,
            integrity_reports: canonical.integrity_summaries,
            session_observed_first: canonical.session_observed_first,
            session_observed_last: canonical.session_observed_last,
            regular_open: canonical.regular_open,
            regular_close: canonical.regular_close,
            complete_session: covers_regular_session(&canonical),
            provider_sequence: "unavailable",
            session_ids: &canonical.session_ids,
            config_hashes: &canonical.config_hashes,
            code_versions: &canonical.code_versions,
            bounded_chain_observations: canonical.bounded_chain_observations,
            selected_contract_counts: &canonical.selected_contract_counts,
            passed: validation.is_ok(),
            failure: validation.as_ref().err().map(ToString::to_string),
        };
        write_report(report_path, &report)?;
        println!("REPORT             {}", report_path.display());
    }
    validation?;
    println!("PASS: recorder session satisfies requested acceptance checks");
    Ok(())
}

fn write_report(path: &Path, report: &AcceptanceReport<'_>) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("partial");
    fs::write(&temporary, serde_json::to_vec_pretty(report)?)?;
    fs::rename(temporary, path)?;
    Ok(())
}

fn audit_raw(path: &PathBuf) -> Result<RawAudit> {
    let mut records = JournalReader::open(path)?;
    let mut audit = RawAudit::default();
    let mut expected_sequence = None;
    while let Some(record) = records.read_next()? {
        let capture: RawCapture = serde_json::from_slice(&record.payload)
            .context("raw capture envelope did not match its schema")?;
        if let Some(expected) = expected_sequence
            && capture.transport_sequence != expected
        {
            audit.local_gaps += 1;
        }
        expected_sequence = Some(capture.transport_sequence.saturating_add(1));
        audit.ids.insert(record.record_id);
        audit.count += 1;
        if capture.source.contains("dxlink") {
            let is_feed = serde_json::from_slice::<serde_json::Value>(&capture.bytes)
                .ok()
                .and_then(|value| value.get("type").cloned())
                .and_then(|value| value.as_str().map(ToOwned::to_owned))
                .as_deref()
                == Some("FEED_DATA");
            if is_feed {
                audit.feed_frames += 1;
                match normalize_dxlink_payload(&capture.bytes, capture.received_at) {
                    Ok(events) => audit.feed_events += events.len(),
                    Err(_) => audit.malformed += 1,
                }
            }
        }
    }
    Ok(audit)
}

fn audit_canonical(path: &PathBuf, raw_ids: &HashSet<EventId>) -> Result<CanonicalAudit> {
    let mut records = JournalReader::open(path)?;
    let mut audit = CanonicalAudit::default();
    while let Some(record) = records.read_next()? {
        let event = record.to_event()?;
        audit.session_ids.insert(event.session_id.to_string());
        audit.config_hashes.insert(event.config_hash.0.clone());
        audit.code_versions.insert(event.code_version.clone());
        audit.count += 1;
        if matches!(
            event.event_type.as_str(),
            "MARKET_QUOTE" | "MARKET_TRADE" | "MARKET_GREEKS" | "MARKET_SUMMARY"
        ) {
            audit.market_events += 1;
        }
        if event
            .causation_id
            .is_some_and(|causation| !raw_ids.contains(&causation))
        {
            audit.orphaned += 1;
        }
        if event.event_type == "MARKET_INTEGRITY_SUMMARY" {
            audit.integrity_summaries += 1;
        }
        if event.event_type == "EQUITY_SESSION_STATE" {
            absorb_session(&mut audit, &event)?;
        }
        if event.event_type == "BOUNDED_OPTION_CHAIN_SELECTED" {
            absorb_bounded_chain(&mut audit, &event)?;
        }
    }
    Ok(audit)
}

fn absorb_bounded_chain(
    audit: &mut CanonicalAudit,
    event: &tasty6_core::EventEnvelope,
) -> Result<()> {
    let selected_count = event
        .payload
        .get("selected_count")
        .and_then(serde_json::Value::as_u64)
        .context("bounded-chain event has no selected_count")?;
    let selected_count = usize::try_from(selected_count)
        .context("bounded-chain selected_count cannot be represented as usize")?;
    let contracts = event
        .payload
        .get("contracts")
        .and_then(serde_json::Value::as_array)
        .context("bounded-chain event has no contracts array")?;
    if contracts.len() != selected_count {
        bail!("bounded-chain selected_count does not match contracts array");
    }
    audit.bounded_chain_observations += 1;
    audit.selected_contract_counts.insert(selected_count);
    Ok(())
}

fn absorb_session(audit: &mut CanonicalAudit, event: &tasty6_core::EventEnvelope) -> Result<()> {
    let data = event
        .payload
        .get("data")
        .context("session event has no data object")?;
    let window = session_window_value(data).context("session event has no regular window")?;
    let open_at = parse_timestamp(window, "open-at")?;
    let close_at = parse_timestamp(window, "close-at")?;
    audit.regular_open.get_or_insert(open_at);
    audit.regular_close.get_or_insert(close_at);
    audit.session_observed_first = Some(
        audit
            .session_observed_first
            .map_or(event.decision_timestamp, |current| {
                current.min(event.decision_timestamp)
            }),
    );
    audit.session_observed_last = Some(
        audit
            .session_observed_last
            .map_or(event.decision_timestamp, |current| {
                current.max(event.decision_timestamp)
            }),
    );
    Ok(())
}

fn session_window_value(data: &serde_json::Value) -> Option<&serde_json::Value> {
    if data.get("open-at").is_some() && data.get("close-at").is_some() {
        return Some(data);
    }
    data.get("next-session")
        .or_else(|| data.get("previous-session"))
        .filter(|window| window.get("open-at").is_some() && window.get("close-at").is_some())
}

fn parse_timestamp(value: &serde_json::Value, field: &str) -> Result<DateTime<Utc>> {
    value
        .get(field)
        .and_then(serde_json::Value::as_str)
        .context("session timestamp is missing")?
        .parse::<DateTime<Utc>>()
        .context("session timestamp is invalid")
}

fn validate(
    raw: &RawAudit,
    canonical: &CanonicalAudit,
    require_complete: bool,
    option_contract_limit: Option<usize>,
) -> Result<()> {
    if raw.count == 0 || canonical.count == 0 {
        bail!("raw and canonical journals must both be nonempty");
    }
    if raw.local_gaps != 0
        || raw.malformed != 0
        || canonical.orphaned != 0
        || raw.feed_events != canonical.market_events
    {
        bail!("continuity, parsing, or lineage checks failed");
    }
    if canonical.integrity_summaries == 0 {
        bail!("canonical journal has no persisted integrity summary");
    }
    if canonical.session_ids.len() != 1
        || canonical.config_hashes.len() != 1
        || canonical.code_versions.len() != 1
    {
        bail!("canonical journal does not have exactly one session/config/code lineage");
    }
    if require_complete && option_contract_limit.is_none() {
        bail!("complete-session qualification requires an option contract limit");
    }
    if let Some(limit) = option_contract_limit
        && (limit == 0
            || canonical.bounded_chain_observations == 0
            || canonical
                .selected_contract_counts
                .iter()
                .any(|count| *count < 2 || *count > limit))
    {
        bail!("observed bounded option chain violates the declared contract limit");
    }
    if require_complete && !covers_regular_session(canonical) {
        bail!("capture does not cover the authoritative regular-session open through close");
    }
    Ok(())
}

fn covers_regular_session(audit: &CanonicalAudit) -> bool {
    audit
        .session_observed_first
        .zip(audit.session_observed_last)
        .zip(audit.regular_open.zip(audit.regular_close))
        .is_some_and(|((first, last), (open, close))| first <= open && last >= close)
}

fn print_audit(raw: &RawAudit, canonical: &CanonicalAudit) {
    println!("RAW_RECORDS       {}", raw.count);
    println!("FEED_FRAMES       {}", raw.feed_frames);
    println!("FEED_EVENTS       {}", raw.feed_events);
    println!("LOCAL_GAPS        {}", raw.local_gaps);
    println!("MALFORMED         {}", raw.malformed);
    println!("CANONICAL_RECORDS {}", canonical.count);
    println!("CANONICAL_MARKET  {}", canonical.market_events);
    println!("ORPHANED          {}", canonical.orphaned);
    println!("INTEGRITY_REPORTS {}", canonical.integrity_summaries);
    println!(
        "CHAIN_OBSERVATIONS {}",
        canonical.bounded_chain_observations
    );
    println!("CONTRACT_COUNTS   {:?}", canonical.selected_contract_counts);
    println!("COMPLETE_SESSION  {}", covers_regular_session(canonical));
    println!("PROVIDER_SEQUENCE unavailable (DXLink contract limitation)");
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn timestamp(value: &str) -> DateTime<Utc> {
        value.parse().unwrap()
    }

    fn complete_canonical() -> CanonicalAudit {
        CanonicalAudit {
            count: 2,
            market_events: 1,
            orphaned: 0,
            integrity_summaries: 1,
            session_observed_first: Some(timestamp("2026-09-16T13:25:00Z")),
            session_observed_last: Some(timestamp("2026-09-16T20:05:00Z")),
            regular_open: Some(timestamp("2026-09-16T13:30:00Z")),
            regular_close: Some(timestamp("2026-09-16T20:00:00Z")),
            session_ids: BTreeSet::from(["session".to_owned()]),
            config_hashes: BTreeSet::from(["config".to_owned()]),
            code_versions: BTreeSet::from(["code".to_owned()]),
            bounded_chain_observations: 1,
            selected_contract_counts: BTreeSet::from([12]),
        }
    }

    #[test]
    fn complete_session_uses_inclusive_boundaries() {
        assert!(covers_regular_session(&complete_canonical()));
        let mut incomplete = complete_canonical();
        incomplete.session_observed_last = Some(timestamp("2026-09-16T19:59:59Z"));
        assert!(!covers_regular_session(&incomplete));
    }

    #[test]
    fn acceptance_report_is_written_atomically() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("acceptance.json");
        let canonical = complete_canonical();
        let report = AcceptanceReport {
            schema_version: 1,
            generated_at: timestamp("2026-09-16T20:05:01Z"),
            raw_path: Path::new("raw.t6j"),
            normalized_path: Path::new("normalized.t6j"),
            require_complete_session: true,
            option_contract_limit: Some(12),
            raw_records: 1,
            feed_frames: 1,
            feed_events: 1,
            local_gaps: 0,
            malformed: 0,
            canonical_records: 2,
            canonical_market_events: 1,
            orphaned: 0,
            integrity_reports: 1,
            session_observed_first: canonical.session_observed_first,
            session_observed_last: canonical.session_observed_last,
            regular_open: canonical.regular_open,
            regular_close: canonical.regular_close,
            complete_session: true,
            provider_sequence: "unavailable",
            session_ids: &canonical.session_ids,
            config_hashes: &canonical.config_hashes,
            code_versions: &canonical.code_versions,
            bounded_chain_observations: canonical.bounded_chain_observations,
            selected_contract_counts: &canonical.selected_contract_counts,
            passed: true,
            failure: None,
        };
        write_report(&path, &report).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(value["passed"], true);
        assert_eq!(value["option_contract_limit"], 12);
        assert_eq!(value["selected_contract_counts"], serde_json::json!([12]));
    }

    #[test]
    fn declared_contract_limit_is_enforced_from_observed_chain() {
        let raw = RawAudit {
            count: 1,
            feed_events: 1,
            ..RawAudit::default()
        };
        let mut canonical = complete_canonical();
        canonical.selected_contract_counts = BTreeSet::from([13]);
        let error = validate(&raw, &canonical, true, Some(12)).unwrap_err();
        assert!(error.to_string().contains("contract limit"));
    }
}
