use super::*;
use std::sync::mpsc::{self, RecvTimeoutError, TrySendError};
use tokio::sync::oneshot;

enum Job {
    Record(Box<Summary>, Option<tauri::AppHandle>),
    Clear(oneshot::Sender<Result<()>>),
    Flush(oneshot::Sender<Result<()>>),
}

// One FIFO keeps clear and shutdown ordered with queued writes. Bound the
// backlog because individual rows may contain multi-megabyte request bodies.
#[derive(Clone)]
pub(super) struct Writer(mpsc::SyncSender<Job>);

impl Writer {
    pub fn start(store: &Arc<Mutex<Store>>, interval: Duration) -> Result<Self> {
        let (tx, rx) = mpsc::sync_channel(16);
        let store = Arc::downgrade(store);
        std::thread::Builder::new()
            .name("request-logs".into())
            .spawn(move || loop {
                let job = rx.recv_timeout(interval);
                let Some(store) = store.upgrade() else { break };
                match job {
                    Ok(Job::Record(row, app)) => {
                        let saved = store.lock().unwrap().record(&row);
                        if let Some(app) = app {
                            if let Err(error) = saved {
                                let _ = app.emit_to("main", "notice", error);
                            }
                            let _ = app.emit_to("main", "request-finished", ());
                        }
                    }
                    Ok(Job::Clear(done)) => {
                        let cleared = store
                            .lock()
                            .unwrap()
                            .db
                            .execute("DELETE FROM requests", [])
                            .map(|_| ())
                            .map_err(|_| IO);
                        let _ = done.send(cleared);
                    }
                    Ok(Job::Flush(done)) => {
                        drop(store);
                        let _ = done.send(Ok(()));
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        let _ = store.lock().unwrap().prune();
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            })
            .map_err(|_| IO)?;
        Ok(Self(tx))
    }

    pub fn record(&self, row: Summary, app: Option<tauri::AppHandle>) {
        let Err(error) = self.0.try_send(Job::Record(Box::new(row), app)) else {
            return;
        };
        let failed = match error {
            TrySendError::Full(job) => {
                tokio::task::block_in_place(|| self.0.send(job).err().map(|e| e.0))
            }
            TrySendError::Disconnected(job) => Some(job),
        };
        if let Some(Job::Record(_, Some(app))) = failed {
            let _ = app.emit_to("main", "notice", IO);
        }
    }

    async fn barrier(&self, job: fn(oneshot::Sender<Result<()>>) -> Job) -> Result<()> {
        let (done, rx) = oneshot::channel();
        let tx = self.0.clone();
        tokio::task::spawn_blocking(move || tx.send(job(done)).map_err(|_| IO))
            .await
            .map_err(|_| IO)??;
        rx.await.map_err(|_| IO)?
    }
    pub async fn flush(&self) -> Result<()> {
        self.barrier(Job::Flush).await
    }
    pub async fn clear(&self) -> Result<()> {
        self.barrier(Job::Clear).await
    }
}
