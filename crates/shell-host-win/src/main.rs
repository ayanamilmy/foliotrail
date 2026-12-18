//! Disposable STA helper. Binary frames only on stdout; no shell pointers cross IPC.
use os_win::ipc::{self, Reply, Request};
use std::{io, path::PathBuf};

#[cfg(windows)]
mod context;
#[cfg(windows)]
mod drag;

fn handle(request: Request) -> Result<Reply, Box<dyn std::error::Error>> {
    match request {
        Request::Ping => Ok(Reply::Ok),
        #[cfg(debug_assertions)]
        Request::Delay => {
            std::thread::sleep(std::time::Duration::from_secs(5));
            Ok(Reply::Ok)
        }
        Request::Thumbnail { path, edge } => {
            if !path.is_absolute() {
                return Err(io::Error::other("absolute path required").into());
            }
            let cache = std::env::var_os("FOLIOTRAIL_PROFILE")
                .map(PathBuf::from)
                .or_else(|| {
                    std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("FolioTrail"))
                })
                .ok_or_else(|| io::Error::other("cache unavailable"))?
                .join("thumbnails");
            #[cfg(windows)]
            let id = os_win::query_file_id_sync(&core_model::VfsPath::from_raw(
                &path.to_string_lossy(),
            ))?;
            #[cfg(not(windows))]
            let id = core_model::FileId::INVALID;
            let t = core_media::thumbnail(&path, id, edge, &cache)?;
            Ok(Reply::Pixels {
                width: t.width,
                height: t.height,
                bgra: t.bgra,
            })
        }
        #[cfg(windows)]
        Request::Annotate(path) => {
            use core_plugin::PluginCapability::{PreviewRenderer, ReadMetadata};
            use std::io::Read;
            let plugin = std::env::var_os("FOLIOTRAIL_PREVIEW_WASM")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .ok_or_else(|| io::Error::other("plugin not configured"))?;
            let mut bytes = Vec::new();
            std::fs::File::open(plugin)?
                .take(65537)
                .read_to_end(&mut bytes)?;
            let size = i64::try_from(path.symlink_metadata()?.len())?;
            Ok(Reply::Annotation(core_plugin::annotation(
                &bytes,
                size,
                &[ReadMetadata, PreviewRenderer],
            )?))
        }
        #[cfg(windows)]
        Request::DragCopy(paths) => {
            drag::start(&paths)?;
            Ok(Reply::Ok)
        }
        #[cfg(windows)]
        Request::Menu(path) => context::query(&path, None),
        #[cfg(windows)]
        Request::Invoke { path, verb } => context::query(&path, Some(&verb)),
        #[cfg(not(windows))]
        _ => Err(io::Error::other("requires Windows").into()),
    }
}
fn main() -> io::Result<()> {
    let input = ipc::read(io::stdin().lock())?;
    let reply = handle(input).unwrap_or_else(|e| Reply::Error(e.to_string()));
    ipc::write(io::stdout().lock(), &reply)
}
