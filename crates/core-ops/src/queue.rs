//! Admission control and cooperative boundaries for the blocking transfer workers.
use crate::OpsError;
use std::sync::{Arc, Condvar, Mutex};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Default)]
pub struct Control {
    cancel: CancellationToken,
    gate: Arc<(Mutex<bool>, Condvar)>,
}
impl Control {
    pub fn token(&self) -> CancellationToken {
        self.cancel.clone()
    }
    pub fn pause(&self, paused: bool) {
        let (lock, cv) = &*self.gate;
        if let Ok(mut v) = lock.lock() {
            *v = paused;
        }
        cv.notify_all();
    }
    pub fn cancel(&self) {
        self.cancel.cancel();
        self.pause(false);
    }
    pub fn checkpoint(&self) {
        let (lock, cv) = &*self.gate;
        if let Ok(g) = lock.lock() {
            drop(cv.wait_while(g, |paused| *paused && !self.cancel.is_cancelled()));
        }
    }
}

#[derive(Debug, Clone)]
pub struct Queues {
    local: Arc<Semaphore>,
    remote: Arc<Semaphore>,
}
impl Default for Queues {
    fn default() -> Self {
        Self {
            local: Arc::new(Semaphore::new(2)),
            remote: Arc::new(Semaphore::new(1)),
        }
    }
}
impl Queues {
    pub async fn admit(
        &self,
        remote: bool,
        control: &Control,
    ) -> Result<OwnedSemaphorePermit, OpsError> {
        let lane = if remote { &self.remote } else { &self.local };
        tokio::select! {
        biased;
        ()=control.cancel.cancelled()=>Err(OpsError::Cancelled),
        result=lane.clone().acquire_owned()=>result.map_err(|_|OpsError::Cancelled)
        }
    }
}
#[tokio::test]
async fn remote_isolation_and_cancel() -> Result<(), OpsError> {
    let queues = Queues::default();
    let ctl = Control::default();
    let _first = queues.admit(true, &ctl).await?;
    let _local = queues.admit(false, &ctl).await?;
    assert!(tokio::time::timeout(
        std::time::Duration::from_millis(10),
        queues.admit(true, &ctl)
    )
    .await
    .is_err());
    ctl.pause(true);
    let paused = ctl.clone();
    let t = tokio::task::spawn_blocking(move || paused.checkpoint());
    ctl.cancel();
    assert!(queues.admit(true, &ctl).await.is_err());
    assert!(t.await.is_ok());
    Ok(())
}
