//! One request per subprocess. A dead or hung handler cannot poison the next request.
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;
const LIMIT: usize = 4 * 1024 * 1024;

#[derive(Serialize, Deserialize, Debug)]
pub enum Request {
    Menu(PathBuf),
    DragCopy(Vec<PathBuf>),
    Invoke {
        path: PathBuf,
        verb: String,
    },
    Thumbnail {
        path: PathBuf,
        edge: u32,
    },
    Annotate(PathBuf),
    Ping,
    #[cfg(debug_assertions)]
    Delay,
}
#[derive(Serialize, Deserialize, Debug)]
pub enum Reply {
    Ok,
    Error(String),
    Annotation(i64),
    Commands(Vec<(String, String)>),
    Pixels {
        width: u32,
        height: u32,
        bgra: Vec<u8>,
    },
}
fn length(n: usize) -> io::Result<usize> {
    if n == 0 || n > LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid frame length",
        ));
    }
    Ok(n)
}
pub fn read<T: DeserializeOwned>(mut input: impl Read) -> io::Result<T> {
    let mut size = [0; 4];
    input.read_exact(&mut size)?;
    let mut payload = vec![0; length(u32::from_le_bytes(size) as usize)?];
    input.read_exact(&mut payload)?;
    Ok(serde_json::from_slice(&payload)?)
}
pub fn write<T: Serialize>(mut output: impl Write, data: &T) -> io::Result<()> {
    let bytes = serde_json::to_vec(data)?;
    output.write_all(&(length(bytes.len())? as u32).to_le_bytes())?;
    output.write_all(&bytes)?;
    output.flush()
}
pub async fn shell(request: Request, cancel: CancellationToken) -> io::Result<Reply> {
    let mut path = std::env::current_exe()?;
    path.set_file_name(format!("shell-host-win{}", std::env::consts::EXE_SUFFIX));
    run(&path, request, cancel).await
}

pub async fn run(path: &Path, request: Request, cancel: CancellationToken) -> io::Result<Reply> {
    if cancel.is_cancelled() {
        return Err(io::ErrorKind::Interrupted.into());
    }
    let mut cmd = tokio::process::Command::new(path);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut input = child
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("no worker input"))?;
    let mut output = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("no worker output"))?;
    let exchange = async {
        let mut frame = Vec::new();
        write(&mut frame, &request)?;
        input.write_all(&frame).await?;
        drop(input);
        let n = length(output.read_u32_le().await? as usize)?;
        let mut bytes = vec![0; n];
        output.read_exact(&mut bytes).await?;
        if !child.wait().await?.success() {
            return Err(io::Error::other("shell worker exited abnormally"));
        }
        Ok(serde_json::from_slice::<Reply>(&bytes)?)
    };
    tokio::select! {
        _=cancel.cancelled()=>Err(io::ErrorKind::Interrupted.into()),
        result=tokio::time::timeout(Duration::from_millis(1500),exchange)=>result.map_err(|_|io::Error::from(io::ErrorKind::TimedOut))?,
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn rejects_unbounded_frames() {
        for bad in [&[0; 4][..], &[255; 4], &[3, 0, 0, 0, 1]] {
            assert!(super::read::<super::Request>(bad).is_err())
        }
    }
}
