//! Out-of-process Windows COM / Shell Extension Sandbox Host.
//!
//! All third-party `IContextMenu`, `IExplorerCommand`, `IThumbnailProvider`, and OLE drag/drop
//! shell DLLs execute exclusively inside this isolated process over framed async IPC with
//! strict per-request timeouts (default 1500ms) so crashes or deadlocks never affect `app-win`.

use tracing::info;

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    info!(
        component = "shell-host-win",
        apartment = "COINIT_APARTMENTTHREADED",
        "FolioTrail COM sandbox host ready (IPC loop pending Phase 1.2)"
    );
}
