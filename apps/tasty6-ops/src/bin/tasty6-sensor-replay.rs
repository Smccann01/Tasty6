use anyhow::{Context, Result};
use clap::Parser;
use std::fs;
use std::path::PathBuf;
use tasty6_options::{SensorReplayFrame, replay_sensor_frames};

#[derive(Parser, Debug)]
#[command(name = "tasty6-sensor-replay")]
#[command(about = "Replay recorded sensor frames and group picks by market state")]
struct Arguments {
    /// JSON array of SensorReplayFrame objects, or { "frames": [...] }.
    fixture: PathBuf,
    #[arg(long)]
    output: Option<PathBuf>,
}

fn main() -> Result<()> {
    let arguments = Arguments::parse();
    let bytes = fs::read(&arguments.fixture)
        .with_context(|| format!("could not read {}", arguments.fixture.display()))?;
    let frames = parse_frames(&bytes)?;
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
