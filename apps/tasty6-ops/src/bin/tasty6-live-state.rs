use anyhow::{Context, Result, bail};
use clap::Parser;
use std::{
    fs,
    os::unix::fs::{FileTypeExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tasty6_ops::{
    live_state::ProjectionMemoryStore,
    projection_transport::{ProjectionSnapshot, read_snapshot_frame, write_snapshot_frame},
};
use tokio::{
    net::{UnixListener, UnixStream},
    sync::watch,
};

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-live-state",
    about = "Bounded single-owner in-memory database and projection fan-out"
)]
struct Arguments {
    #[arg(long)]
    ingest_socket: PathBuf,
    #[arg(long)]
    subscribe_socket: PathBuf,
    /// Zero runs until interrupted.
    #[arg(long, default_value_t = 0)]
    duration_seconds: u64,
}

#[tokio::main]
async fn main() -> Result<()> {
    let arguments = Arguments::parse();
    if arguments.ingest_socket == arguments.subscribe_socket {
        bail!("ingest and subscribe sockets must be different")
    }
    let ingest = bind_socket(&arguments.ingest_socket)?;
    let subscribe = bind_socket(&arguments.subscribe_socket)?;
    let store = Arc::new(Mutex::new(ProjectionMemoryStore::open()?));
    let (sender, receiver) = watch::channel::<Option<Arc<ProjectionSnapshot>>>(None);
    tokio::spawn(run_ingest(ingest, Arc::clone(&store), sender));
    tokio::spawn(run_subscribers(subscribe, receiver));
    println!("LIVE_STATE       SQLITE_MEMORY");
    println!("INGEST_SOCKET    {}", arguments.ingest_socket.display());
    println!("SUBSCRIBE_SOCKET {}", arguments.subscribe_socket.display());
    println!("FILESYSTEM_WRITES NONE");
    if arguments.duration_seconds == 0 {
        tokio::signal::ctrl_c()
            .await
            .context("could not receive shutdown signal")?;
    } else {
        tokio::select! {
            result = tokio::signal::ctrl_c() => {
                result.context("could not receive shutdown signal")?;
            }
            () = tokio::time::sleep(Duration::from_secs(arguments.duration_seconds)) => {}
        }
    }
    let stats = store
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .stats()?;
    println!("LIVE_STATE_STOPPED {}", serde_json::to_string(&stats)?);
    Ok(())
}

fn bind_socket(path: &Path) -> Result<UnixListener> {
    let parent = path.parent().context("live-state socket has no parent")?;
    fs::create_dir_all(parent)?;
    if let Ok(metadata) = fs::symlink_metadata(path) {
        if !metadata.file_type().is_socket() {
            bail!("refusing to replace non-socket path {}", path.display())
        }
        fs::remove_file(path)?;
    }
    let listener =
        UnixListener::bind(path).with_context(|| format!("could not bind {}", path.display()))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

async fn run_ingest(
    listener: UnixListener,
    store: Arc<Mutex<ProjectionMemoryStore>>,
    sender: watch::Sender<Option<Arc<ProjectionSnapshot>>>,
) {
    loop {
        let Ok((mut stream, _)) = listener.accept().await else {
            continue;
        };
        let store = Arc::clone(&store);
        let sender = sender.clone();
        tokio::spawn(async move {
            loop {
                let Ok(Some(snapshot)) = read_snapshot_frame(&mut stream).await else {
                    return;
                };
                let snapshot = Arc::new(snapshot);
                let accepted = store
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .publish(snapshot.as_ref())
                    .unwrap_or(false);
                if accepted {
                    sender.send_replace(Some(snapshot));
                }
            }
        });
    }
}

async fn run_subscribers(
    listener: UnixListener,
    receiver: watch::Receiver<Option<Arc<ProjectionSnapshot>>>,
) {
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            continue;
        };
        tokio::spawn(serve_subscriber(stream, receiver.clone()));
    }
}

async fn serve_subscriber(
    mut stream: UnixStream,
    mut receiver: watch::Receiver<Option<Arc<ProjectionSnapshot>>>,
) {
    let mut last_generation = None;
    loop {
        let current = receiver.borrow_and_update().clone();
        if let Some(snapshot) = current
            && last_generation != Some((snapshot.run_id.clone(), snapshot.generation))
        {
            let Ok(encoded) = serde_json::to_vec(snapshot.as_ref()) else {
                return;
            };
            if write_snapshot_frame(&mut stream, &encoded).await.is_err() {
                return;
            }
            last_generation = Some((snapshot.run_id.clone(), snapshot.generation));
        }
        if receiver.changed().await.is_err() {
            return;
        }
    }
}
