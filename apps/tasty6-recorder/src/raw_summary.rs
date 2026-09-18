use anyhow::Result;
use clap::Parser;
use journal::JournalReader;
use std::collections::BTreeMap;
use std::path::PathBuf;
use tasty6_market::{RawCapture, normalize_dxlink_payload};

#[derive(Debug, Parser)]
#[command(name = "tasty6-raw-summary")]
#[command(about = "Summarize raw recorder frames without printing payload contents")]
struct Arguments {
    segment: PathBuf,
}

fn main() -> Result<()> {
    let arguments = Arguments::parse();
    let mut records = JournalReader::open_streaming(arguments.segment)?;
    let mut summary = BTreeMap::<String, u64>::new();
    while let Some(record) = records.read_next()? {
        let capture: RawCapture = serde_json::from_slice(&record.payload)?;
        let key = classify(&capture);
        *summary.entry(key).or_default() += 1;
    }
    for (kind, count) in summary {
        println!("{count:>8}  {kind}");
    }
    Ok(())
}

fn classify(capture: &RawCapture) -> String {
    if !capture.source.contains("dxlink") {
        return format!("REST {}", capture.source);
    }
    let parsed: serde_json::Value = match serde_json::from_slice(&capture.bytes) {
        Ok(value) => value,
        Err(_) => return "DXLINK INVALID_JSON".to_owned(),
    };
    let shape = if let Some(object) = parsed.as_object() {
        let frame_type = object
            .get("type")
            .and_then(serde_json::Value::as_str)
            .map_or_else(|| "OBJECT_NO_TYPE".to_owned(), ToOwned::to_owned);
        if frame_type == "FEED_DATA" {
            let lengths = object
                .get("data")
                .and_then(serde_json::Value::as_array)
                .map(|data| {
                    data.iter()
                        .filter_map(serde_json::Value::as_array)
                        .map(Vec::len)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            format!("{frame_type} row_lengths={lengths:?}")
        } else {
            frame_type
        }
    } else if parsed.is_array() {
        "TOP_LEVEL_ARRAY".to_owned()
    } else {
        "NON_OBJECT".to_owned()
    };
    match normalize_dxlink_payload(&capture.bytes, capture.received_at) {
        Ok(events) => format!("DXLINK {shape} OK events={}", events.len()),
        Err(error) => format!("DXLINK {shape} ERROR {error}"),
    }
}
