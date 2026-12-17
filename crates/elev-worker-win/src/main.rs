//! On-demand UAC elevated file-operations worker executable.

use tracing::info;

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    info!(
        component = "elev-worker-win",
        "FolioTrail elevated worker ready (IPC protocol pending Phase 1.2)"
    );
}
