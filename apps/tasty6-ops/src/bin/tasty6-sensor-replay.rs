use anyhow::{Context, Result};
use clap::Parser;
use journal::JournalReader;
use std::fs;
use std::path::{Path, PathBuf};
use tasty6_options::{
    SensorReplayContext, SensorReplayFrame, load_daily_bar_cache, load_economic_calendar,
    load_sensor_cache, replay_sensor_frames, sensor_frame_from_tastycast_forecast,
};

#[derive(Parser, Debug)]
#[command(name = "tasty6-sensor-replay")]
#[command(about = "Replay recorded sensor frames and group picks by market state")]
struct Arguments {
    /// JSON array of SensorReplayFrame objects, or { "frames": [...] }.
    fixture: Option<PathBuf>,
    /// Recorded session directory with tastycast/forecasts.t6j.
    #[arg(long)]
    session: Option<PathBuf>,
    #[arg(long)]
    output: Option<PathBuf>,
    /// Maximum TastyCast forecast frames to keep after striding.
    #[arg(long, default_value_t = 400)]
    max_frames: usize,
    /// Keep every Nth forecast event.
    #[arg(long, default_value_t = 25)]
    stride: usize,
    #[arg(long, default_value = "data/operations/sensor-cache.json")]
    sensor_cache_file: PathBuf,
    #[arg(long, default_value = "data/operations/daily-bars.json")]
    daily_bars_file: PathBuf,
    #[arg(long, default_value = "config/economic-calendar.json")]
    economic_calendar_file: PathBuf,
}

fn main() -> Result<()> {
    let arguments = Arguments::parse();
    let frames = if let Some(session) = arguments.session.as_deref() {
        frames_from_session(
            session,
            &arguments,
        )?
    } else {
        let fixture = arguments
            .fixture
            .as_ref()
            .context("pass a fixture path or --session")?;
        let bytes = fs::read(fixture).with_context(|| format!("could not read {}", fixture.display()))?;
        parse_frames(&bytes)?
    };
    let report = replay_sensor_frames(&frames);
    let encoded = serde_json::to_vec_pretty(&report)?;
    if let Some(output) = arguments.output {
        if let Some(parent) = output.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&output, &encoded)?;
        println!("SENSOR_REPLAY  {} frames", report.frame_count);
        println!("NO_TRADE       {}", report.no_trade_count);
        println!("OUTPUT         {}", output.display());
        for (state, picks) in &report.picks_by_state {
            let summary = picks
                .iter()
                .map(|(pick, count)| format!("{pick}={count}"))
                .collect::<Vec<_>>()
                .join(" ");
            println!("STATE          {state}  {summary}");
        }
    } else {
        println!("{}", String::from_utf8_lossy(&encoded));
    }
    Ok(())
}

fn parse_frames(bytes: &[u8]) -> Result<Vec<SensorReplayFrame>> {
    if let Ok(frames) = serde_json::from_slice::<Vec<SensorReplayFrame>>(bytes) {
        return Ok(frames);
    }
    let wrapped: serde_json::Value = serde_json::from_slice(bytes)?;
    let frames = wrapped
        .get("frames")
        .context("fixture must be an array or an object with frames[]")?;
    serde_json::from_value(frames.clone()).context("frames[] did not match SensorReplayFrame")
}

fn frames_from_session(session: &Path, arguments: &Arguments) -> Result<Vec<SensorReplayFrame>> {
    let journal_path = session.join("tastycast").join("forecasts.t6j");
    let mut reader = JournalReader::open_streaming(&journal_path)
        .with_context(|| format!("could not open {}", journal_path.display()))?;
    let mut extras = SensorReplayContext {
        cache: load_sensor_cache(&arguments.sensor_cache_file),
        bars: load_daily_bar_cache(&arguments.daily_bars_file),
        calendar: load_economic_calendar(&arguments.economic_calendar_file),
        index_p_up: std::collections::BTreeMap::new(),
        two_expiries: false,
    };
    let stride = arguments.stride.max(1);
    let mut seen = 0_usize;
    let mut frames = Vec::new();
    while let Some(record) = reader.read_next()? {
        let Ok(event) = record.to_event() else {
            continue;
        };
        if event.event_type != "TASTYCAST_FORECAST" {
            continue;
        }
        seen += 1;
        if !seen.is_multiple_of(stride) {
            continue;
        }
        if let Some(symbol) = event.payload.get("symbol").and_then(serde_json::Value::as_str) {
            if let Some(probability) = event
                .payload
                .get("horizons")
                .and_then(serde_json::Value::as_array)
                .and_then(|horizons| {
                    horizons
                        .iter()
                        .find(|horizon| {
                            horizon
                                .get("horizonSeconds")
                                .and_then(serde_json::Value::as_u64)
                                == Some(300)
                        })
                        .or_else(|| horizons.first())
                        .and_then(|horizon| {
                            horizon
                                .get("probabilityUp")
                                .and_then(serde_json::Value::as_f64)
                        })
                })
            {
                extras
                    .index_p_up
                    .insert(symbol.to_ascii_uppercase(), probability);
            }
        }
        if let Some(frame) = sensor_frame_from_tastycast_forecast(&event.payload, &extras) {
            frames.push(frame);
        }
        if frames.len() >= arguments.max_frames {
            break;
        }
    }
    Ok(frames)
}
