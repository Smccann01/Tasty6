use anyhow::{Context, Result, bail};
use chrono::{Duration as ChronoDuration, Utc};
use clap::{ArgAction, Parser, ValueEnum};
use journal::JournalReader;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tasty6_core::{OperatingMode, SessionId, SystemConfig, hash_config};
use tasty6_market::{
    AccessToken, DxlinkSubscription, EquityOption, EquitySessionInfo, EquityTradingInfo,
    MarketRecorder, OptionRootHydration, OptionRosterCommand, OptionSubscriptionManager,
    ReadOnlyTastyClient, SubscriptionOutcome, TastyCredentials, TastyEnvironment,
    fetch_daily_candles, load_tasty_credentials, parse_active_equities, parse_chain,
    parse_equity_session, parse_equity_trading_info, parse_market_metrics, parse_reference_price,
    run_dxlink_stream, run_dxlink_stream_orchestrated,
};
use tasty6_movers::{
    DailyMoverTracker, DailyTrackingConfig, MoverConfig, MoverEngine, TrackedMover, TrackingReason,
};
use tasty6_replay::SnapshotBuilder;
use tokio::{sync::mpsc, time::sleep};

const BUILTIN_MOVER_UNIVERSE: &str = include_str!("../../../config/mover-universe.txt");

#[derive(Parser, Debug)]
#[command(name = "tasty6-recorder")]
#[command(about = "Read-only tastytrade market recorder; contains no order capability")]
struct Arguments {
    #[arg(long, default_value = "SPY")]
    symbol: String,
    #[arg(long, default_value_t = 12)]
    max_contracts: usize,
    #[arg(long, default_value_t = 60)]
    duration_seconds: u64,
    #[arg(long, value_enum, default_value_t = EnvironmentArgument::Production)]
    environment: EnvironmentArgument,
    #[arg(long, default_value = "data/recordings")]
    data_dir: PathBuf,
    #[arg(long)]
    session_name: Option<String>,
    /// Optional whitespace-delimited discovery universe. Defaults to the versioned built-in list.
    #[arg(long)]
    mover_universe_file: Option<PathBuf>,
    #[arg(long, default_value_t = 100)]
    max_mover_symbols: usize,
    /// Optional daily tracking-roster JSON (or whitespace symbol list) whose underlyings also
    /// receive bounded option-chain subscriptions. The primary symbol is always included.
    #[arg(long)]
    option_underlyings_file: Option<PathBuf>,
    /// Derive the daily 10-up/10-down roster in-process and rotate focused option subscriptions.
    /// Disable only for frozen-roster qualification or feed diagnostics.
    #[arg(long, default_value_t = true, action = ArgAction::Set)]
    dynamic_mover_options: bool,
    /// Refresh each admitted mover's bounded contract selection without restarting the feed.
    #[arg(long, default_value_t = 900)]
    chain_refresh_seconds: u64,
    /// Optional atomically published JSON containing symbols with open SIM/LIVE positions. The
    /// file is reloaded on every mover frame so position management can pin option subscriptions.
    #[arg(long)]
    position_pins_file: Option<PathBuf>,
    /// Optional research-only roots. They may consume spare root capacity but never displace an
    /// operating position, the primary context root, or a selected discovery mover.
    #[arg(long)]
    research_pins_file: Option<PathBuf>,
    /// Refuse to run unless tastytrade marks the equity as eligible for overnight trading.
    #[arg(long)]
    require_overnight_permitted: bool,
    /// Timestamped market-metrics + VIX cache consumed by the session engine sensor.
    #[arg(long, default_value = "data/operations/sensor-cache.json")]
    sensor_cache_file: PathBuf,
    /// Rolling daily OHLC used for pre-open 20/50 SMA and 10-day ATR.
    #[arg(long, default_value = "data/operations/daily-bars.json")]
    daily_bars_file: PathBuf,
    /// Authenticate, write market-metrics + VIX, pull historical daily bars, then exit.
    /// Does not open a DXLink quote stream or keep a session running.
    #[arg(long, default_value_t = false)]
    seed_sensor_feeds: bool,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum EnvironmentArgument {
    Production,
    Certification,
}

impl From<EnvironmentArgument> for TastyEnvironment {
    fn from(value: EnvironmentArgument) -> Self {
        match value {
            EnvironmentArgument::Production => Self::Production,
            EnvironmentArgument::Certification => Self::Certification,
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let arguments = Arguments::parse();
    validate_arguments(&arguments)?;
    Box::pin(run(arguments)).await
}

struct CaptureStreamRequest<'a> {
    client: &'a ReadOnlyTastyClient,
    credentials: &'a TastyCredentials,
    access_token: AccessToken,
    quote_token: &'a tasty6_market::QuoteToken,
    subscription: DxlinkSubscription,
    mover_universe: &'a [tasty6_market::ActiveEquityInfo],
    initial_roots: &'a [String],
    selected_options: &'a [EquityOption],
    maximum_contracts: usize,
    market_closed: bool,
    chain_refresh_seconds: u64,
    position_pins_file: Option<&'a PathBuf>,
    research_pins_file: Option<&'a PathBuf>,
    code_version: &'a str,
    duration: Duration,
    dynamic: bool,
}

#[allow(clippy::too_many_lines)]
async fn run(arguments: Arguments) -> Result<()> {
    let environment = TastyEnvironment::from(arguments.environment);
    if environment == TastyEnvironment::Certification {
        bail!("certification does not provide market data; use --environment production");
    }
    if arguments.seed_sensor_feeds {
        return seed_sensor_feeds_and_exit(&arguments).await;
    }

    let symbol = arguments.symbol.to_ascii_uppercase();
    let option_underlyings =
        load_option_underlyings(arguments.option_underlyings_file.as_ref(), &symbol)?;
    let mut requested_movers = load_mover_universe(
        arguments.mover_universe_file.as_ref(),
        &symbol,
        arguments.max_mover_symbols,
    )?;
    merge_option_underlyings(
        &mut requested_movers,
        &option_underlyings,
        arguments.max_mover_symbols,
    )?;
    let session_name = arguments.session_name.unwrap_or_else(|| {
        format!(
            "{}-{}",
            Utc::now().format("%Y%m%dT%H%M%SZ"),
            symbol.replace('/', "_")
        )
    });
    let session_id = SessionId::derived(&format!("tastytrade-production/{session_name}"));
    let session_directory = arguments.data_dir.join(&session_name);
    fs::create_dir_all(&session_directory)
        .with_context(|| format!("could not create {}", session_directory.display()))?;

    let config = recorder_config(
        &symbol,
        arguments.max_contracts,
        arguments.require_overnight_permitted,
        &requested_movers,
        &option_underlyings,
        arguments.dynamic_mover_options,
        arguments.chain_refresh_seconds,
        arguments.position_pins_file.as_ref(),
        arguments.research_pins_file.as_ref(),
    );
    let config_hash = hash_config(&config)?;
    let raw_path = session_directory.join("raw.t6j");
    let normalized_path = session_directory.join("normalized.t6j");
    let code_version = executable_code_version()?;
    let mut recorder = MarketRecorder::open(
        &raw_path,
        &normalized_path,
        session_id,
        config_hash,
        &code_version,
    )?;

    println!("SESSION        {session_name}");
    println!("UNDERLYING     {symbol}");
    println!("MODE           READ_ONLY_PRODUCTION");
    println!("AUTH           KEYRING");
    println!("CODE_VERSION   {code_version}");

    let credentials = load_tasty_credentials(environment).await?;
    let client = ReadOnlyTastyClient::new(environment)?;
    let access_token = client.authenticate(&credentials).await?;

    let (reference_price, selected, market_session, trading_info) = acquire_configured_chains(
        &client,
        &access_token,
        &mut recorder,
        &symbol,
        &option_underlyings,
        arguments.max_contracts,
        arguments.require_overnight_permitted,
    )
    .await?;

    let mover_universe = acquire_mover_universe(
        &client,
        &access_token,
        &mut recorder,
        &requested_movers,
        &symbol,
        &trading_info,
    )
    .await?;

    let mut poll_symbols = option_underlyings.clone();
    for extra in ["SPY", "QQQ", "IWM"] {
        if !poll_symbols
            .iter()
            .any(|item| item.eq_ignore_ascii_case(extra))
        {
            poll_symbols.push(extra.to_owned());
        }
    }
    let sensor_poller = tokio::spawn(poll_sensor_cache(
        client.clone(),
        credentials.clone(),
        poll_symbols.clone(),
        arguments.sensor_cache_file.clone(),
    ));

    let quote_token = client.quote_token(&access_token).await?;
    match seed_daily_bars(
        &quote_token,
        &poll_symbols,
        &arguments.daily_bars_file,
        Duration::from_secs(20),
    )
    .await {
        Ok(count) => println!(
            "DAILY_BARS     {count} symbols -> {}",
            arguments.daily_bars_file.display()
        ),
        Err(error) => eprintln!("DAILY_BARS     {error}"),
    }
    let subscription = stream_subscription(
        &mover_universe,
        &selected,
        &market_session,
        trading_info.overnight_trading_permitted,
    );
    print_stream_configuration(
        &market_session,
        &trading_info,
        &subscription,
        reference_price,
        &access_token,
        &quote_token,
    );
    println!("OPTION_ROOTS   {}", option_underlyings.len());

    execute_capture_stream(
        CaptureStreamRequest {
            client: &client,
            credentials: &credentials,
            access_token,
            quote_token: &quote_token,
            subscription,
            mover_universe: &mover_universe,
            initial_roots: &option_underlyings,
            selected_options: &selected,
            maximum_contracts: arguments.max_contracts,
            market_closed: !market_session.state.eq_ignore_ascii_case("open"),
            chain_refresh_seconds: arguments.chain_refresh_seconds,
            position_pins_file: arguments.position_pins_file.as_ref(),
            research_pins_file: arguments.research_pins_file.as_ref(),
            code_version: &code_version,
            duration: Duration::from_secs(arguments.duration_seconds),
            dynamic: arguments.dynamic_mover_options,
        },
        &mut recorder,
    )
    .await?;
    sensor_poller.abort();
    let ending_token = client.authenticate(&credentials).await?;
    let ending_state = capture_equity_session(&client, &ending_token, &mut recorder).await?;
    println!("ENDING_STATE   {}", ending_state.state);
    recorder.record_integrity_summary(Utc::now())?;
    print_result(&recorder);
    Ok(())
}

async fn execute_capture_stream(
    request: CaptureStreamRequest<'_>,
    recorder: &mut MarketRecorder,
) -> Result<()> {
    if request.dynamic {
        println!("OPTION_ROTATION DYNAMIC_DAILY_MOVER_ROSTER");
        Box::pin(run_dynamic_mover_stream(
            request.client,
            request.credentials,
            request.access_token,
            request.quote_token,
            request.subscription,
            recorder,
            request.mover_universe,
            request.initial_roots,
            request.selected_options,
            request.maximum_contracts,
            request.market_closed,
            request.chain_refresh_seconds,
            request.position_pins_file,
            request.research_pins_file,
            request.code_version,
            request.duration,
        ))
        .await
    } else {
        println!("OPTION_ROTATION FROZEN_STARTUP_ROSTER");
        run_dxlink_stream(
            request.quote_token,
            &request.subscription,
            recorder,
            request.duration,
        )
        .await
        .map_err(Into::into)
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_dynamic_mover_stream(
    client: &ReadOnlyTastyClient,
    credentials: &TastyCredentials,
    access_token: AccessToken,
    quote_token: &tasty6_market::QuoteToken,
    subscription: DxlinkSubscription,
    recorder: &mut MarketRecorder,
    mover_universe: &[tasty6_market::ActiveEquityInfo],
    initial_roots: &[String],
    selected_options: &[EquityOption],
    maximum_contracts: usize,
    market_closed: bool,
    chain_refresh_seconds: u64,
    position_pins_file: Option<&PathBuf>,
    research_pins_file: Option<&PathBuf>,
    code_version: &str,
    duration: Duration,
) -> Result<()> {
    let manager = seeded_subscription_manager(initial_roots, selected_options)?;
    let (command_sender, command_receiver) = mpsc::channel(64);
    let event_reader = JournalReader::open_streaming(recorder.normalized_path())?;
    let stream = async {
        run_dxlink_stream_orchestrated(
            quote_token,
            subscription,
            command_receiver,
            manager,
            recorder,
            duration,
        )
        .await
        .context("dynamic DXLink stream failed")
    };
    let control = run_mover_option_controller(
        client.clone(),
        credentials.clone(),
        access_token,
        mover_universe,
        initial_roots,
        maximum_contracts,
        i32::from(market_closed),
        chain_refresh_seconds,
        position_pins_file,
        research_pins_file,
        code_version,
        event_reader,
        command_sender,
        duration,
    );
    tokio::try_join!(stream, control)?;
    Ok(())
}

fn seeded_subscription_manager(
    roots: &[String],
    selected_options: &[EquityOption],
) -> Result<OptionSubscriptionManager> {
    let mut manager = OptionSubscriptionManager::default();
    for root in roots {
        match manager.admit(root)? {
            SubscriptionOutcome::HydrationRequired { .. } => {}
            _ => bail!("initial option root did not enter hydration"),
        }
        let contracts = selected_options
            .iter()
            .filter(|option| option.underlying_symbol.eq_ignore_ascii_case(root))
            .map(|option| option.streamer_symbol.clone())
            .collect::<Vec<_>>();
        if contracts.len() < 2 {
            bail!("initial option root has fewer than two selected contracts");
        }
        let _ = manager.activate(root, contracts)?;
    }
    Ok(manager)
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
async fn run_mover_option_controller(
    client: ReadOnlyTastyClient,
    credentials: TastyCredentials,
    mut access_token: AccessToken,
    mover_universe: &[tasty6_market::ActiveEquityInfo],
    initial_roots: &[String],
    maximum_contracts: usize,
    minimum_days_to_expiration: i32,
    chain_refresh_seconds: u64,
    position_pins_file: Option<&PathBuf>,
    research_pins_file: Option<&PathBuf>,
    code_version: &str,
    mut events: JournalReader,
    commands: mpsc::Sender<OptionRosterCommand>,
    duration: Duration,
) -> Result<()> {
    let symbols = mover_universe
        .iter()
        .map(|equity| equity.symbol.to_ascii_uppercase())
        .collect::<Vec<_>>();
    let primary = symbols
        .first()
        .context("dynamic mover universe is empty")?
        .clone();
    let mut config = MoverConfig::vertical_slice(&primary);
    config.symbols.clone_from(&symbols);
    config.benchmark_symbol = symbols.iter().find(|symbol| *symbol == "SPY").cloned();
    config.decision_interval_ms = 30_000;
    let mut mover_engine = MoverEngine::new(config, code_version)?;
    let mut tracker = DailyMoverTracker::new(DailyTrackingConfig::default());
    let mut snapshots = SnapshotBuilder::for_symbols(symbols);
    let mut subscribed = initial_roots
        .iter()
        .map(|symbol| symbol.to_ascii_uppercase())
        .collect::<BTreeSet<_>>();
    let mut hydrated_at = initial_roots
        .iter()
        .map(|symbol| (symbol.to_ascii_uppercase(), Utc::now()))
        .collect::<BTreeMap<_, _>>();
    let started = tokio::time::Instant::now();
    while started.elapsed() < duration {
        let Some(record) = events.read_next_available()? else {
            sleep(Duration::from_millis(5)).await;
            continue;
        };
        let event = record.to_event()?;
        if !matches!(
            event.event_type.as_str(),
            "MARKET_QUOTE" | "MARKET_TRADE" | "MARKET_GREEKS" | "MARKET_SUMMARY"
        ) {
            continue;
        }
        let snapshot = snapshots.apply(&event)?;
        let observations = mover_engine.apply(&event, &snapshot)?;
        let Some(first) = observations.first() else {
            continue;
        };
        let position_pins = load_position_pins(position_pins_file)?;
        let research_pins = load_position_pins(research_pins_file)?;
        let tracking = tracker.update(
            &first.trading_session_date,
            first.decision_timestamp,
            &observations,
            &position_pins,
        );
        let mut desired = bounded_desired_option_roster(
            &primary,
            &tracking.roster,
            &research_pins,
            tasty6_market::MAXIMUM_OPTION_ROOTS,
        );
        add_spare_research_roots(
            &mut desired,
            &research_pins,
            tasty6_market::MAXIMUM_OPTION_ROOTS,
        );
        if desired.is_empty() {
            continue;
        }
        synchronize_option_roster(
            &client,
            &credentials,
            &mut access_token,
            &commands,
            &desired,
            &mut subscribed,
            &mut hydrated_at,
            maximum_contracts,
            minimum_days_to_expiration,
            chain_refresh_seconds,
            first.decision_timestamp,
        )
        .await?;
    }
    Ok(())
}

/// Applies the qualified `DXLink` root ceiling without weakening position safety. Open-position
/// pins win, the primary context root is retained when room remains, and discovery capacity is
/// split between upside and downside movers. A larger discovery roster therefore degrades to
/// forecast-only symbols instead of terminating the recorder.
fn bounded_desired_option_roster(
    primary: &str,
    roster: &[TrackedMover],
    accepted_roots: &BTreeSet<String>,
    maximum_roots: usize,
) -> BTreeSet<String> {
    let mut selected = BTreeSet::new();
    for mover in roster
        .iter()
        .filter(|mover| mover.reason == TrackingReason::OpenPosition)
    {
        if selected.len() == maximum_roots {
            return selected;
        }
        selected.insert(mover.symbol.to_ascii_uppercase());
    }
    if selected.len() < maximum_roots {
        selected.insert(primary.to_ascii_uppercase());
    }
    for symbol in accepted_roots {
        if selected.len() == maximum_roots {
            break;
        }
        selected.insert(symbol.to_ascii_uppercase());
    }
    let upside = roster
        .iter()
        .filter(|mover| mover.reason == TrackingReason::TopUp)
        .collect::<Vec<_>>();
    let downside = roster
        .iter()
        .filter(|mover| mover.reason == TrackingReason::TopDown)
        .collect::<Vec<_>>();
    let mut offset = 0;
    while selected.len() < maximum_roots && (offset < upside.len() || offset < downside.len()) {
        if let Some(mover) = upside.get(offset) {
            selected.insert(mover.symbol.to_ascii_uppercase());
        }
        if selected.len() == maximum_roots {
            break;
        }
        if let Some(mover) = downside.get(offset) {
            selected.insert(mover.symbol.to_ascii_uppercase());
        }
        offset += 1;
    }
    selected
}

/// Research subscriptions are opportunistic only. This function never removes an operating root;
/// a full operating roster therefore admits no research-only root.
fn add_spare_research_roots(
    selected: &mut BTreeSet<String>,
    research_roots: &BTreeSet<String>,
    maximum_roots: usize,
) {
    for symbol in research_roots {
        if selected.len() >= maximum_roots {
            break;
        }
        selected.insert(symbol.to_ascii_uppercase());
    }
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
async fn synchronize_option_roster(
    client: &ReadOnlyTastyClient,
    credentials: &TastyCredentials,
    access_token: &mut AccessToken,
    commands: &mpsc::Sender<OptionRosterCommand>,
    desired: &BTreeSet<String>,
    subscribed: &mut BTreeSet<String>,
    hydrated_at: &mut BTreeMap<String, chrono::DateTime<Utc>>,
    maximum_contracts: usize,
    minimum_days_to_expiration: i32,
    chain_refresh_seconds: u64,
    at: chrono::DateTime<Utc>,
) -> Result<()> {
    let mut additions = desired.difference(subscribed).cloned().collect::<Vec<_>>();
    let mut removals = subscribed.difference(desired).cloned().collect::<Vec<_>>();
    additions.sort();
    removals.sort();

    while let Some(symbol) = additions.first().cloned() {
        if subscribed.len() == tasty6_market::MAXIMUM_OPTION_ROOTS {
            // `bounded_desired_option_roster` makes this branch mathematically unlikely, but a
            // control-plane/state mismatch must degrade by deferring an admission, never kill the
            // market recorder. The next complete mover frame retries reconciliation.
            let Some(remove) = removals.first().cloned() else {
                break;
            };
            commands
                .send(OptionRosterCommand::Release {
                    underlying_symbol: remove.clone(),
                })
                .await
                .context("option-roster control plane disconnected")?;
            subscribed.remove(&remove);
            hydrated_at.remove(&remove);
            removals.remove(0);
        }
        send_hydration(
            client,
            credentials,
            access_token,
            commands,
            &symbol,
            maximum_contracts,
            minimum_days_to_expiration,
        )
        .await?;
        subscribed.insert(symbol.clone());
        hydrated_at.insert(symbol, at);
        additions.remove(0);
    }

    for symbol in removals {
        if subscribed.len() == 1 {
            break;
        }
        commands
            .send(OptionRosterCommand::Release {
                underlying_symbol: symbol.clone(),
            })
            .await
            .context("option-roster control plane disconnected")?;
        subscribed.remove(&symbol);
        hydrated_at.remove(&symbol);
    }

    let refresh_before = at - ChronoDuration::seconds(chain_refresh_seconds.cast_signed());
    for symbol in desired.intersection(subscribed) {
        if hydrated_at
            .get(symbol)
            .is_some_and(|last| *last > refresh_before)
        {
            continue;
        }
        send_hydration(
            client,
            credentials,
            access_token,
            commands,
            symbol,
            maximum_contracts,
            minimum_days_to_expiration,
        )
        .await?;
        hydrated_at.insert(symbol.clone(), at);
    }
    Ok(())
}

async fn send_hydration(
    client: &ReadOnlyTastyClient,
    credentials: &TastyCredentials,
    access_token: &mut AccessToken,
    commands: &mpsc::Sender<OptionRosterCommand>,
    symbol: &str,
    maximum_contracts: usize,
    minimum_days_to_expiration: i32,
) -> Result<()> {
    if access_token.expires_at() <= Utc::now() + ChronoDuration::seconds(60) {
        *access_token = client.authenticate(credentials).await?;
    }
    let (quote_response, chain_response) = tokio::try_join!(
        client.underlying_quote(access_token, symbol),
        client.option_chain(access_token, symbol)
    )?;
    commands
        .send(OptionRosterCommand::Hydrate(OptionRootHydration {
            underlying_symbol: symbol.to_owned(),
            quote_response,
            chain_response,
            maximum_contracts,
            minimum_days_to_expiration,
        }))
        .await
        .context("option-roster control plane disconnected")?;
    Ok(())
}

fn stream_subscription(
    mover_universe: &[tasty6_market::ActiveEquityInfo],
    selected_options: &[EquityOption],
    market_session: &EquitySessionInfo,
    overnight_permitted: bool,
) -> DxlinkSubscription {
    let open = market_session.state.eq_ignore_ascii_case("open");
    let (activity_start, activity_end) = if open || overnight_permitted {
        (
            market_session.feed_activity_start,
            market_session.feed_activity_end,
        )
    } else {
        (market_session.open_at, market_session.close_at)
    };
    DxlinkSubscription {
        underlying_streamer_symbols: mover_universe
            .iter()
            .map(|equity| equity.streamer_symbol.clone())
            .collect(),
        option_streamer_symbols: selected_options
            .iter()
            .map(|contract| contract.streamer_symbol.clone())
            .collect(),
        activity_start: Some(activity_start),
        activity_end: Some(activity_end),
    }
}

fn executable_code_version() -> Result<String> {
    let executable = env::current_exe().context("could not locate the running recorder binary")?;
    Ok(format!(
        "{}+sha256:{}",
        env!("CARGO_PKG_VERSION"),
        tasty6_core::sha256_file(&executable)
            .with_context(|| format!("could not fingerprint {}", executable.display()))?
    ))
}

fn enforce_overnight_requirement(required: bool, trading_info: &EquityTradingInfo) -> Result<()> {
    if required && !trading_info.overnight_trading_permitted {
        bail!("equity is not marked as overnight-trading permitted by tastytrade");
    }
    Ok(())
}

fn print_stream_configuration(
    market_session: &EquitySessionInfo,
    trading_info: &EquityTradingInfo,
    subscription: &DxlinkSubscription,
    reference_price: f64,
    access_token: &AccessToken,
    quote_token: &tasty6_market::QuoteToken,
) {
    println!("MARKET_STATE   {}", market_session.state);
    println!("REGULAR_OPEN   {}", market_session.open_at.to_rfc3339());
    println!("REGULAR_CLOSE  {}", market_session.close_at.to_rfc3339());
    println!(
        "FEED_WINDOW    {} .. {}",
        subscription
            .activity_start
            .map(|at| at.to_rfc3339())
            .unwrap_or_else(|| "UNBOUNDED".to_owned()),
        subscription
            .activity_end
            .map(|at| at.to_rfc3339())
            .unwrap_or_else(|| "UNBOUNDED".to_owned())
    );
    println!(
        "OVERNIGHT      {}",
        trading_info.overnight_trading_permitted
    );
    println!("STREAM_SYMBOL  {}", trading_info.streamer_symbol);
    println!(
        "MOVER_SCOPE    {}",
        if subscription.underlying_streamer_symbols.len() == 1 {
            "FOCUSED_UNDERLYING"
        } else {
            "BOUNDED_OPTIONABLE_UNIVERSE"
        }
    );
    println!(
        "MOVER_SYMBOLS  {}",
        subscription.underlying_streamer_symbols.len()
    );
    println!("REFERENCE      {reference_price:.4}");
    println!(
        "CONTRACTS      {}",
        subscription.option_streamer_symbols.len()
    );
    println!("STREAM_LEVEL   {}", quote_token.level);
    println!("ACCESS_EXPIRY  {}", access_token.expires_at().to_rfc3339());
    if let Some(expires_at) = quote_token.expires_at {
        println!("QUOTE_EXPIRY   {}", expires_at.to_rfc3339());
    }
}

fn validate_arguments(arguments: &Arguments) -> Result<()> {
    if !(2..=12).contains(&arguments.max_contracts) {
        bail!("--max-contracts must be between 2 and the Build 1 qualified limit of 12");
    }
    if arguments.duration_seconds == 0 {
        bail!("--duration-seconds must be greater than zero");
    }
    if !(1..=100).contains(&arguments.max_mover_symbols) {
        bail!("--max-mover-symbols must be between 1 and 100");
    }
    if arguments.chain_refresh_seconds < 60 || arguments.chain_refresh_seconds > 3_600 {
        bail!("--chain-refresh-seconds must be between 60 and 3600");
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn recorder_config(
    symbol: &str,
    max_contracts: usize,
    require_overnight_permitted: bool,
    mover_symbols: &[String],
    option_underlyings: &[String],
    dynamic_mover_options: bool,
    chain_refresh_seconds: u64,
    position_pins_file: Option<&PathBuf>,
    research_pins_file: Option<&PathBuf>,
) -> SystemConfig {
    let mut config = SystemConfig::baseline(OperatingMode::Research);
    config
        .settings
        .insert("provider".to_owned(), json!("tastytrade"));
    config
        .settings
        .insert("environment".to_owned(), json!("production"));
    config.settings.insert("symbol".to_owned(), json!(symbol));
    config
        .settings
        .insert("max_contracts".to_owned(), json!(max_contracts));
    config.settings.insert(
        "require_overnight_permitted".to_owned(),
        json!(require_overnight_permitted),
    );
    config
        .settings
        .insert("mover_symbols".to_owned(), json!(mover_symbols));
    config
        .settings
        .insert("option_underlyings".to_owned(), json!(option_underlyings));
    config.settings.insert(
        "dynamic_mover_options".to_owned(),
        json!(dynamic_mover_options),
    );
    config.settings.insert(
        "chain_refresh_seconds".to_owned(),
        json!(chain_refresh_seconds),
    );
    config.settings.insert(
        "position_pins_source".to_owned(),
        json!(position_pins_file.map(|path| path.display().to_string())),
    );
    config.settings.insert(
        "research_pins_source".to_owned(),
        json!(research_pins_file.map(|path| path.display().to_string())),
    );
    config
}

fn load_position_pins(path: Option<&PathBuf>) -> Result<BTreeSet<String>> {
    let Some(path) = path else {
        return Ok(BTreeSet::new());
    };
    let bytes = fs::read(path)
        .with_context(|| format!("could not read position-pin file {}", path.display()))?;
    let value: serde_json::Value = serde_json::from_slice(&bytes)
        .with_context(|| format!("position-pin file is invalid JSON: {}", path.display()))?;
    let raw_symbols = if let Some(symbols) =
        value.get("symbols").and_then(serde_json::Value::as_array)
    {
        symbols
            .iter()
            .map(|item| {
                item.as_str()
                    .context("position-pin symbols[] entries must be strings")
                    .map(str::to_owned)
            })
            .collect::<Result<Vec<_>>>()?
    } else if let Some(positions) = value.get("positions").and_then(serde_json::Value::as_array) {
        positions
            .iter()
            .filter(|item| {
                item.get("status")
                    .and_then(serde_json::Value::as_str)
                    .is_none_or(|status| !status.eq_ignore_ascii_case("CLOSED"))
            })
            .map(|item| {
                item.get("symbol")
                    .and_then(serde_json::Value::as_str)
                    .context("open position is missing symbol")
                    .map(str::to_owned)
            })
            .collect::<Result<Vec<_>>>()?
    } else if let Some(symbols) = value.as_array() {
        symbols
            .iter()
            .map(|item| {
                item.as_str()
                    .context("position-pin array entries must be strings")
                    .map(str::to_owned)
            })
            .collect::<Result<Vec<_>>>()?
    } else {
        bail!("position-pin JSON must contain symbols[], positions[], or be a string array")
    };
    raw_symbols
        .into_iter()
        .map(|symbol| normalized_symbol(&symbol))
        .collect()
}

fn load_option_underlyings(path: Option<&PathBuf>, primary_symbol: &str) -> Result<Vec<String>> {
    let Some(path) = path else {
        return Ok(vec![normalized_symbol(primary_symbol)?]);
    };
    let contents = fs::read_to_string(path)
        .with_context(|| format!("could not read option-underlyings file {}", path.display()))?;
    parse_option_underlyings(&contents, primary_symbol)
}

fn parse_option_underlyings(contents: &str, primary_symbol: &str) -> Result<Vec<String>> {
    const MAXIMUM_OPTION_UNDERLYINGS: usize = 20;
    let primary = normalized_symbol(primary_symbol)?;
    let mut ordered = vec![primary.clone()];
    let mut seen = BTreeSet::from([primary]);
    let parsed_json = serde_json::from_str::<serde_json::Value>(contents).ok();
    let symbols = if let Some(value) = parsed_json {
        value
            .get("roster")
            .and_then(serde_json::Value::as_array)
            .context("option-underlyings JSON must contain roster[]")?
            .iter()
            .map(|entry| {
                entry
                    .get("symbol")
                    .and_then(serde_json::Value::as_str)
                    .context("option-underlyings roster entry is missing symbol")
                    .map(str::to_owned)
            })
            .collect::<Result<Vec<_>>>()?
    } else {
        contents
            .lines()
            .flat_map(|line| {
                let content = line.split_once('#').map_or(line, |(before, _)| before);
                content.split_whitespace().map(str::to_owned)
            })
            .collect::<Vec<_>>()
    };
    for raw in symbols {
        let symbol = normalized_symbol(&raw)?;
        if seen.insert(symbol.clone()) {
            ordered.push(symbol);
        }
    }
    if ordered.len() > MAXIMUM_OPTION_UNDERLYINGS {
        bail!(
            "option-underlyings file exceeds the bounded limit of {MAXIMUM_OPTION_UNDERLYINGS} symbols"
        );
    }
    Ok(ordered)
}

fn merge_option_underlyings(
    mover_symbols: &mut Vec<String>,
    option_underlyings: &[String],
    maximum: usize,
) -> Result<()> {
    let mut seen = mover_symbols.iter().cloned().collect::<BTreeSet<_>>();
    for symbol in option_underlyings {
        if seen.insert(symbol.clone()) {
            if mover_symbols.len() == maximum {
                bail!(
                    "option-underlyings do not fit within --max-mover-symbols; increase the explicit bound"
                );
            }
            mover_symbols.push(symbol.clone());
        }
    }
    Ok(())
}

async fn acquire_configured_chains(
    client: &ReadOnlyTastyClient,
    access_token: &AccessToken,
    recorder: &mut MarketRecorder,
    primary_symbol: &str,
    option_underlyings: &[String],
    maximum_contracts: usize,
    require_overnight_permitted: bool,
) -> Result<(f64, Vec<EquityOption>, EquitySessionInfo, EquityTradingInfo)> {
    let (reference_price, mut selected, market_session, trading_info) = acquire_bounded_chain(
        client,
        access_token,
        recorder,
        primary_symbol,
        maximum_contracts,
    )
    .await?;
    enforce_overnight_requirement(require_overnight_permitted, &trading_info)?;
    for option_underlying in option_underlyings
        .iter()
        .filter(|item| *item != primary_symbol)
    {
        let (_, contracts, _, option_trading_info) = acquire_bounded_chain(
            client,
            access_token,
            recorder,
            option_underlying,
            maximum_contracts,
        )
        .await?;
        enforce_overnight_requirement(require_overnight_permitted, &option_trading_info)?;
        selected.extend(contracts);
    }
    Ok((reference_price, selected, market_session, trading_info))
}

fn normalized_symbol(raw: &str) -> Result<String> {
    let symbol = raw.trim().to_ascii_uppercase();
    if symbol.is_empty()
        || symbol.len() > 16
        || !symbol
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'.' | b'-'))
    {
        bail!("option-underlyings file contains invalid symbol");
    }
    Ok(symbol)
}

fn load_mover_universe(
    path: Option<&PathBuf>,
    primary_symbol: &str,
    maximum: usize,
) -> Result<Vec<String>> {
    let contents = path.map_or_else(
        || Ok(BUILTIN_MOVER_UNIVERSE.to_owned()),
        |path| {
            fs::read_to_string(path)
                .with_context(|| format!("could not read mover universe {}", path.display()))
        },
    )?;
    let mut ordered = Vec::new();
    let mut seen = BTreeSet::new();
    let primary = primary_symbol.trim().to_ascii_uppercase();
    ordered.push(primary.clone());
    seen.insert(primary);
    if maximum == 1 {
        return Ok(ordered);
    }
    for line in contents.lines() {
        let content = line.split_once('#').map_or(line, |(before, _)| before);
        for token in content.split_whitespace() {
            let symbol = token.to_ascii_uppercase();
            if symbol.len() > 16
                || !symbol
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'.' | b'-'))
            {
                bail!("mover universe contains invalid symbol");
            }
            if seen.insert(symbol.clone()) {
                ordered.push(symbol);
            }
            if ordered.len() == maximum {
                return Ok(ordered);
            }
        }
    }
    if ordered.is_empty() {
        bail!("mover universe must contain at least one symbol");
    }
    Ok(ordered)
}

async fn acquire_mover_universe(
    client: &ReadOnlyTastyClient,
    access_token: &AccessToken,
    recorder: &mut MarketRecorder,
    requested: &[String],
    primary_symbol: &str,
    primary_trading: &EquityTradingInfo,
) -> Result<Vec<tasty6_market::ActiveEquityInfo>> {
    const PAGE_SIZE: usize = 1_000;
    const MAXIMUM_PAGES: usize = 10;
    let wanted = requested.iter().cloned().collect::<BTreeSet<_>>();
    let mut discovered = BTreeMap::from([(
        primary_symbol.to_owned(),
        tasty6_market::ActiveEquityInfo {
            symbol: primary_symbol.to_owned(),
            streamer_symbol: primary_trading.streamer_symbol.clone(),
            active: true,
            illiquid: false,
            options_closing_only: false,
            index: false,
            etf: false,
        },
    )]);
    let mut last_capture = None;
    for page_offset in 0..MAXIMUM_PAGES {
        let response = client
            .active_equities(access_token, PAGE_SIZE, page_offset)
            .await?;
        let raw = recorder.capture_raw(
            format!("tastytrade-rest/{}", response.endpoint),
            "application/json",
            response.received_at,
            response.body,
        )?;
        let item_count = serde_json::from_slice::<serde_json::Value>(&raw.capture.bytes)
            .ok()
            .and_then(|value| {
                value
                    .pointer("/data/items")
                    .and_then(serde_json::Value::as_array)
                    .map(std::vec::Vec::len)
            })
            .unwrap_or_default();
        for equity in parse_active_equities(&raw.capture.bytes)? {
            if wanted.contains(&equity.symbol) {
                discovered.insert(equity.symbol.clone(), equity);
            }
        }
        last_capture = Some(raw);
        if discovered.len() == wanted.len() || item_count < PAGE_SIZE {
            break;
        }
    }

    let selected = requested
        .iter()
        .filter_map(|symbol| discovered.get(symbol))
        .filter(|equity| {
            equity.active && !equity.illiquid && !equity.options_closing_only && !equity.index
        })
        .cloned()
        .collect::<Vec<_>>();
    if selected.is_empty() {
        bail!("validated optionable mover universe contains no symbols");
    }
    let selected_symbols = selected
        .iter()
        .map(|equity| equity.symbol.as_str())
        .collect::<BTreeSet<_>>();
    let omitted = requested
        .iter()
        .filter(|symbol| !selected_symbols.contains(symbol.as_str()))
        .collect::<Vec<_>>();
    let raw = last_capture.context("active-equities discovery returned no broker response")?;
    recorder.record_reference(
        &raw,
        "MOVER_UNIVERSE_SELECTED",
        json!({
            "scope": if requested.len() == 1 { "FOCUSED_UNDERLYING" } else { "BOUNDED_OPTIONABLE_UNIVERSE" },
            "requested_count": requested.len(),
            "selected_count": selected.len(),
            "omitted": omitted,
            "symbols": selected,
        }),
    )?;
    Ok(selected)
}

async fn acquire_bounded_chain(
    client: &ReadOnlyTastyClient,
    access_token: &AccessToken,
    recorder: &mut MarketRecorder,
    symbol: &str,
    max_contracts: usize,
) -> Result<(f64, Vec<EquityOption>, EquitySessionInfo, EquityTradingInfo)> {
    let market_state = capture_equity_session(client, access_token, recorder).await?;

    let equity_response = client.equity_instrument(access_token, symbol).await?;
    let equity_raw = recorder.capture_raw(
        format!("tastytrade-rest/{}", equity_response.endpoint),
        "application/json",
        equity_response.received_at,
        equity_response.body,
    )?;
    let trading_info = parse_equity_trading_info(&equity_raw.capture.bytes)?;
    let equity_value: serde_json::Value = serde_json::from_slice(&equity_raw.capture.bytes)
        .context("equity instrument JSON could not be decoded after raw capture")?;
    recorder.record_reference(&equity_raw, "UNDERLYING_TRADING_METADATA", equity_value)?;

    let quote_response = client.underlying_quote(access_token, symbol).await?;
    let quote_raw = recorder.capture_raw(
        format!("tastytrade-rest/{}", quote_response.endpoint),
        "application/json",
        quote_response.received_at,
        quote_response.body,
    )?;
    let reference_price = parse_reference_price(&quote_raw.capture.bytes)?;
    let quote_value: serde_json::Value = serde_json::from_slice(&quote_raw.capture.bytes)
        .context("underlying quote JSON could not be decoded after raw capture")?;
    recorder.record_reference(&quote_raw, "UNDERLYING_QUOTE_SNAPSHOT", quote_value)?;

    let chain_response = client.option_chain(access_token, symbol).await?;
    let chain_raw = recorder.capture_raw(
        format!("tastytrade-rest/{}", chain_response.endpoint),
        "application/json",
        chain_response.received_at,
        chain_response.body,
    )?;
    let full_chain = parse_chain(&chain_raw.capture.bytes)?;
    let minimum_dte = i32::from(!market_state.state.eq_ignore_ascii_case("open"));
    let selected = tasty6_market::select_bounded_chain_with_minimum_dte(
        &full_chain,
        Some(reference_price),
        max_contracts,
        minimum_dte,
    );
    if selected.len() < 2 {
        bail!("bounded option selection returned fewer than two eligible contracts");
    }
    recorder.record_reference(
        &chain_raw,
        "BOUNDED_OPTION_CHAIN_SELECTED",
        json!({
            "underlying": symbol,
            "reference_price": reference_price,
            "full_chain_count": full_chain.len(),
            "selected_count": selected.len(),
            "contracts": selected,
        }),
    )?;

    Ok((reference_price, selected, market_state, trading_info))
}

async fn capture_equity_session(
    client: &ReadOnlyTastyClient,
    access_token: &AccessToken,
    recorder: &mut MarketRecorder,
) -> Result<EquitySessionInfo> {
    let session_response = client.equity_session(access_token).await?;
    let session_raw = recorder.capture_raw(
        format!("tastytrade-rest/{}", session_response.endpoint),
        "application/json",
        session_response.received_at,
        session_response.body,
    )?;
    let market_state = parse_equity_session(&session_raw.capture.bytes)?;
    let session_value: serde_json::Value = serde_json::from_slice(&session_raw.capture.bytes)
        .context("equity-session JSON could not be decoded after raw capture")?;
    recorder.record_reference(&session_raw, "EQUITY_SESSION_STATE", session_value)?;
    Ok(market_state)
}

fn print_result(recorder: &MarketRecorder) {
    let metrics = recorder.metrics();
    println!("RAW_RECORDS    {}", metrics.raw_records);
    println!("NORMALIZED     {}", metrics.normalized_events);
    println!("MALFORMED      {}", metrics.malformed_payloads);
    println!("REPEATED_RAW   {}", metrics.exact_payload_repetitions);
    println!("CROSSED        {}", metrics.crossed_quotes);
    println!("TIME_REGRESS   {}", metrics.receive_timestamp_regressions);
    println!("STALE_WINDOWS  {}", metrics.stale_intervals);
    println!("DISCONNECTS    {}", metrics.disconnects);
    println!("RECONNECTS     {}", metrics.reconnects);
    println!("LOCAL_GAPS     {}", metrics.local_sequence_gaps);
    println!("PROVIDER_SEQ   unavailable");
    println!("RAW_JOURNAL    {}", recorder.raw_path().display());
    println!("CANONICAL      {}", recorder.normalized_path().display());
    println!("JOURNAL        HEALTHY");
}

async fn poll_sensor_cache(
    client: ReadOnlyTastyClient,
    credentials: TastyCredentials,
    symbols: Vec<String>,
    cache_path: PathBuf,
) {
    let mut interval = tokio::time::interval(Duration::from_secs(180));
    loop {
        interval.tick().await;
        match refresh_sensor_cache(&client, &credentials, &symbols, &cache_path).await {
            Ok(count) => println!("SENSOR_CACHE    {count} symbols -> {}", cache_path.display()),
            Err(error) => eprintln!("SENSOR_CACHE    {error}"),
        }
    }
}

async fn refresh_sensor_cache(
    client: &ReadOnlyTastyClient,
    credentials: &TastyCredentials,
    symbols: &[String],
    cache_path: &Path,
) -> Result<usize> {
    let token = client.authenticate(credentials).await?;
    let metrics_response = client.market_metrics(&token, symbols).await?;
    let metrics = parse_market_metrics(&metrics_response.body)?;
    let vix = match client.index_quote(&token, "VIX").await {
        Ok(response) => parse_reference_price(&response.body).ok(),
        Err(_) => None,
    };
    let now = Utc::now();
    let mut mapped = BTreeMap::new();
    for metric in &metrics {
        mapped.insert(
            metric.symbol.clone(),
            json!({
                "ivRank": metric.iv_rank,
                "ivMinusHv": metric.iv_minus_hv,
                "iv5dChange": metric.iv_5d_change,
                "liquidityRating": metric.liquidity_rating,
                "nextEarnings": metric.next_earnings,
                "impliedVolatility": metric.implied_volatility,
            }),
        );
    }
    let cache = json!({
        "version": "sensor-cache-v1",
        "cachedAt": now,
        "vix": vix,
        "vixAsOf": now,
        "metrics": mapped,
    });
    let parent = cache_path.parent().context("sensor cache path has no parent")?;
    fs::create_dir_all(parent)?;
    let partial = cache_path.with_extension("partial");
    fs::write(&partial, serde_json::to_vec_pretty(&cache)?)?;
    fs::rename(partial, cache_path)?;
    Ok(metrics.len())
}

async fn seed_sensor_feeds_and_exit(arguments: &Arguments) -> Result<()> {
    let symbol = arguments.symbol.to_ascii_uppercase();
    let mut poll_symbols = vec![symbol];
    for extra in ["SPY", "QQQ", "IWM"] {
        if !poll_symbols
            .iter()
            .any(|item| item.eq_ignore_ascii_case(extra))
        {
            poll_symbols.push(extra.to_owned());
        }
    }
    println!("MODE           SEED_SENSOR_FEEDS");
    println!("AUTH           KEYRING");
    let credentials = load_tasty_credentials(TastyEnvironment::Production).await?;
    let client = ReadOnlyTastyClient::new(TastyEnvironment::Production)?;
    let access_token = client.authenticate(&credentials).await?;
    let metrics = refresh_sensor_cache(
        &client,
        &credentials,
        &poll_symbols,
        &arguments.sensor_cache_file,
    )
    .await
    .context("sensor cache")?;
    println!(
        "SENSOR_CACHE    {metrics} symbols -> {}",
        arguments.sensor_cache_file.display()
    );
    let quote_token = client.quote_token(&access_token).await?;
    let bars = seed_daily_bars(
        &quote_token,
        &poll_symbols,
        &arguments.daily_bars_file,
        Duration::from_secs(60),
    )
    .await
    .context("daily bars")?;
    println!(
        "DAILY_BARS     {bars} symbols -> {}",
        arguments.daily_bars_file.display()
    );
    println!("SEED_SENSOR_FEEDS=PASS");
    Ok(())
}

async fn seed_daily_bars(
    quote_token: &tasty6_market::QuoteToken,
    symbols: &[String],
    path: &Path,
    timeout: Duration,
) -> Result<usize> {
    let from = Utc::now() - ChronoDuration::days(80);
    let fetched = fetch_daily_candles(quote_token, symbols, from, timeout).await?;
    let mut cache: serde_json::Value = if path.exists() {
        serde_json::from_slice(&fs::read(path)?).unwrap_or_else(|_| {
            json!({"version":"daily-bars-v1","symbols":{}})
        })
    } else {
        json!({"version":"daily-bars-v1","symbols":{}})
    };
    if cache.get("symbols").is_none() {
        cache["symbols"] = json!({});
    }
    let symbols_obj = cache
        .get_mut("symbols")
        .and_then(serde_json::Value::as_object_mut)
        .context("daily-bars symbols object")?;
    for (symbol, bars) in &fetched {
        let rows = bars
            .iter()
            .map(|bar| {
                json!({
                    "date": bar.date,
                    "open": bar.open,
                    "high": bar.high,
                    "low": bar.low,
                    "close": bar.close,
                })
            })
            .collect::<Vec<_>>();
        symbols_obj.insert(symbol.clone(), serde_json::Value::Array(rows));
    }
    cache["version"] = json!("daily-bars-v1");
    let parent = path.parent().context("daily bars path has no parent")?;
    fs::create_dir_all(parent)?;
    let partial = path.with_extension("partial");
    fs::write(&partial, serde_json::to_vec_pretty(&cache)?)?;
    fs::rename(partial, path)?;
    Ok(fetched.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasty6_movers::MoverDirection;

    fn tracked(
        symbol: &str,
        reason: TrackingReason,
        direction: MoverDirection,
        rank: u32,
    ) -> TrackedMover {
        let at = chrono::DateTime::parse_from_rfc3339("2026-09-18T13:30:00Z")
            .unwrap()
            .to_utc();
        TrackedMover {
            symbol: symbol.to_owned(),
            trading_session_date: "2026-09-18".to_owned(),
            direction,
            direction_rank: Some(rank),
            reason,
            entered_at: at,
            last_observed_at: Some(at),
        }
    }

    #[test]
    fn focused_qualification_universe_contains_only_the_primary_symbol() {
        assert_eq!(
            load_mover_universe(None, "SPY", 1).unwrap(),
            vec!["SPY".to_owned()]
        );
    }

    #[test]
    fn built_in_discovery_universe_is_unique_and_bounded() {
        let symbols = load_mover_universe(None, "SPY", 100).unwrap();
        assert!(symbols.len() > 40);
        assert!(symbols.len() <= 100);
        assert_eq!(symbols.first().map(String::as_str), Some("SPY"));
        assert_eq!(symbols.iter().collect::<BTreeSet<_>>().len(), symbols.len());
    }

    #[test]
    fn default_option_underlyings_contain_only_primary() {
        assert_eq!(
            load_option_underlyings(None, "spy").unwrap(),
            vec!["SPY".to_owned()]
        );
    }

    #[test]
    fn option_underlyings_merge_without_duplicates() {
        let mut movers = vec!["SPY".to_owned(), "AMD".to_owned()];
        merge_option_underlyings(
            &mut movers,
            &["SPY".to_owned(), "AMD".to_owned(), "NVDA".to_owned()],
            3,
        )
        .unwrap();
        assert_eq!(movers, vec!["SPY", "AMD", "NVDA"]);
    }

    #[test]
    fn option_underlyings_cannot_escape_mover_bound() {
        let mut movers = vec!["SPY".to_owned()];
        let error = merge_option_underlyings(&mut movers, &["AMD".to_owned()], 1).unwrap_err();
        assert!(error.to_string().contains("max-mover-symbols"));
    }

    #[test]
    fn tracking_roster_json_becomes_bounded_option_roots() {
        let roots = parse_option_underlyings(
            r#"{"roster":[{"symbol":"AMD"},{"symbol":"NVDA"},{"symbol":"AMD"}]}"#,
            "SPY",
        )
        .unwrap();
        assert_eq!(roots, vec!["SPY", "AMD", "NVDA"]);
    }

    #[test]
    fn whitespace_option_roots_are_supported_for_operations() {
        let roots = parse_option_underlyings("amd nvda # comment\ncoin", "SPY").unwrap();
        assert_eq!(roots, vec!["SPY", "AMD", "NVDA", "COIN"]);
    }

    #[test]
    fn open_position_projection_becomes_subscription_pins() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("position-pins.json");
        fs::write(
            &path,
            r#"{"positions":[{"symbol":"amd","status":"OPEN"},{"symbol":"SPY","status":"CLOSED"},{"symbol":"nvda","status":"EXIT_PENDING"}]}"#,
        )
        .unwrap();
        assert_eq!(
            load_position_pins(Some(&path)).unwrap(),
            BTreeSet::from(["AMD".to_owned(), "NVDA".to_owned()])
        );
    }

    #[test]
    fn malformed_position_pin_source_fails_closed() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("position-pins.json");
        fs::write(&path, r#"{"symbols":["AMD",42]}"#).unwrap();
        assert!(load_position_pins(Some(&path)).is_err());
    }

    #[test]
    fn option_roster_capacity_prioritizes_pins_primary_and_balanced_movers() {
        let mut roster = (1..=4)
            .map(|rank| {
                tracked(
                    &format!("PIN{rank}"),
                    TrackingReason::OpenPosition,
                    MoverDirection::Flat,
                    rank,
                )
            })
            .collect::<Vec<_>>();
        for rank in 1..=10 {
            roster.push(tracked(
                &format!("UP{rank}"),
                TrackingReason::TopUp,
                MoverDirection::Up,
                rank,
            ));
            roster.push(tracked(
                &format!("DOWN{rank}"),
                TrackingReason::TopDown,
                MoverDirection::Down,
                rank,
            ));
        }

        let desired = bounded_desired_option_roster("SPY", &roster, &BTreeSet::new(), 20);

        assert_eq!(desired.len(), 20);
        assert!(desired.contains("SPY"));
        assert!((1..=4).all(|rank| desired.contains(&format!("PIN{rank}"))));
        let upside = desired
            .iter()
            .filter(|symbol| symbol.starts_with("UP"))
            .count();
        let downside = desired
            .iter()
            .filter(|symbol| symbol.starts_with("DOWN"))
            .count();
        assert!(upside.abs_diff(downside) <= 1);
    }

    #[test]
    fn accepted_forecast_roots_take_slots_before_movers() {
        let mut roster = Vec::new();
        for rank in 1..=10 {
            roster.push(tracked(
                &format!("UP{rank}"),
                TrackingReason::TopUp,
                MoverDirection::Up,
                rank,
            ));
            roster.push(tracked(
                &format!("DOWN{rank}"),
                TrackingReason::TopDown,
                MoverDirection::Down,
                rank,
            ));
        }
        let accepted = BTreeSet::from(["AMD".to_owned(), "USO".to_owned(), "XLE".to_owned()]);
        let desired = bounded_desired_option_roster("SPY", &roster, &accepted, 8);
        assert!(desired.contains("SPY"));
        assert!(desired.contains("AMD"));
        assert!(desired.contains("USO"));
        assert!(desired.contains("XLE"));
        assert_eq!(desired.len(), 8);
    }

    #[test]
    fn research_roots_only_use_spare_capacity() {
        let mut full = BTreeSet::from(["SPY".to_owned(), "AMD".to_owned()]);
        add_spare_research_roots(&mut full, &BTreeSet::from(["NVDA".to_owned()]), 2);
        assert_eq!(full, BTreeSet::from(["AMD".to_owned(), "SPY".to_owned()]));

        let mut spare = BTreeSet::from(["SPY".to_owned()]);
        add_spare_research_roots(
            &mut spare,
            &BTreeSet::from(["AMD".to_owned(), "NVDA".to_owned()]),
            2,
        );
        assert_eq!(spare, BTreeSet::from(["AMD".to_owned(), "SPY".to_owned()]));
    }
}
