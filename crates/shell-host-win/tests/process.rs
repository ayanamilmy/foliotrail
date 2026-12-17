use os_win::ipc::{run, Reply, Request};
use std::path::Path;
use tokio_util::sync::CancellationToken;
#[tokio::test]
async fn timeout_crash_and_fresh_process() -> Result<(), Box<dyn std::error::Error>> {
    let exe = Path::new(env!("CARGO_BIN_EXE_shell-host-win"));
    #[cfg(debug_assertions)]
    {
        let start = std::time::Instant::now();
        assert!(
            matches!(run(exe,Request::Delay,CancellationToken::new()).await,Err(e) if e.kind()==std::io::ErrorKind::TimedOut)
        );
        assert!(start.elapsed().as_secs() < 4);
    }
    let mut bad = std::process::Command::new(exe)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    assert!(!bad.wait()?.success());
    assert!(matches!(
        run(exe, Request::Ping, CancellationToken::new()).await?,
        Reply::Ok
    ));
    #[cfg(windows)]
    {
        let temp = tempfile::tempdir()?;
        let file = temp.path().join("test.txt");
        std::fs::write(&file, b"example")?;
        let answer = run(exe, Request::Menu(file), CancellationToken::new()).await?;
        assert!(matches!(answer, Reply::Commands(_)), "{answer:?}");
    }
    Ok(())
}
