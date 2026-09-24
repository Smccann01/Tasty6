use anyhow::{Context, Result, bail};
use clap::Parser;
use serde::Serialize;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::PathBuf;
use tasty6_wave::{ActionEvent, WAVE_AUTHORITY, WaveEvaluation, WaveFrame, WaveTrader};

#[derive(Serialize)]
struct WaveEvidenceRecord<'a> {
    frame: &'a WaveFrame,
    action_event: ActionEvent,
    evaluation: &'a WaveEvaluation,
    authority: &'static str,
}

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-wave",
    about = "Run the deterministic SIM/research-only Wave Trader over causal JSONL frames"
)]
struct Cli {
    /// Chronologically ordered JSONL `WaveFrame` input.
    input: PathBuf,
    /// Optional JSONL output. Existing files are never overwritten.
    #[arg(long)]
    output: Option<PathBuf>,
    /// Optional sidecar state root. Writes immutable evidence to `evaluations.jsonl` and atomically
    /// publishes one bounded `latest/<SYMBOL>.json` view for the session engine.
    #[arg(long)]
    state_dir: Option<PathBuf>,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if cli.output.as_ref().is_some_and(|path| path.exists()) {
        bail!("refusing to overwrite Wave Trader output")
    }
    let input = File::open(&cli.input)
        .with_context(|| format!("open WaveFrame input {}", cli.input.display()))?;
    let mut output: Box<dyn Write> = if let Some(path) = &cli.output {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        Box::new(BufWriter::new(
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .with_context(|| format!("create output {}", path.display()))?,
        ))
    } else {
        Box::new(BufWriter::new(io::stdout().lock()))
    };
    let mut trader = WaveTrader::default();
    let mut state_journal = cli
        .state_dir
        .as_ref()
        .map(|root| {
            fs::create_dir_all(root.join("latest"))?;
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(root.join("evaluations.jsonl"))
                .map(BufWriter::new)
        })
        .transpose()?;
    let mut count = 0_u64;
    for (line_index, line) in BufReader::new(input).lines().enumerate() {
        let line = line.with_context(|| format!("read input line {}", line_index + 1))?;
        if line.trim().is_empty() {
            continue;
        }
        let frame: WaveFrame = serde_json::from_str(&line)
            .with_context(|| format!("decode WaveFrame line {}", line_index + 1))?;
        let evaluation = trader
            .evaluate(&frame)
            .with_context(|| format!("evaluate WaveFrame line {}", line_index + 1))?;
        serde_json::to_writer(&mut output, &evaluation)?;
        output.write_all(b"\n")?;
        if let Some(journal) = &mut state_journal {
            serde_json::to_writer(
                &mut *journal,
                &WaveEvidenceRecord {
                    frame: &frame,
                    action_event: ActionEvent::from(&evaluation.action),
                    evaluation: &evaluation,
                    authority: WAVE_AUTHORITY,
                },
            )?;
            journal.write_all(b"\n")?;
        }
        if let Some(root) = &cli.state_dir {
            publish_latest(root, &evaluation)?;
        }
        count = count.saturating_add(1);
    }
    output.flush()?;
    if let Some(journal) = &mut state_journal {
        journal.flush()?;
    }
    eprintln!("PASS: {count} Wave Trader frames evaluated");
    eprintln!("AUTHORITY: {WAVE_AUTHORITY}");
    Ok(())
}

fn publish_latest(root: &std::path::Path, evaluation: &tasty6_wave::WaveEvaluation) -> Result<()> {
    let symbol = &evaluation.action.symbol;
    if symbol.is_empty()
        || !symbol.bytes().all(|byte| {
            byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'.' || byte == b'-'
        })
    {
        bail!("unsafe Wave Trader symbol for latest-state path")
    }
    let latest = root.join("latest").join(format!("{symbol}.json"));
    let temporary = root.join("latest").join(format!(".{symbol}.json.tmp"));
    let bytes = serde_json::to_vec(evaluation)?;
    fs::write(&temporary, bytes)?;
    fs::rename(temporary, latest)?;
    Ok(())
}
