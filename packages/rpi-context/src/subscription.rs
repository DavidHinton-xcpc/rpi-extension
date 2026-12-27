//! Coalesce transient values. No disk writes on the streaming callback thread.
use rpi_context_api::{Live, Publisher};
use std::{
    io,
    path::PathBuf,
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

pub(crate) struct Subscription {
    latest: Arc<Mutex<Option<Live>>>,
    wake: Option<mpsc::SyncSender<()>>,
    task: Option<thread::JoinHandle<()>>,
}
impl Subscription {
    pub fn start(path: PathBuf) -> io::Result<Self> {
        let publisher = Publisher::open(path)?;
        let latest = Arc::new(Mutex::new(None));
        let pending = Arc::clone(&latest);
        let (tx, rx) = mpsc::sync_channel(1);
        let task = thread::Builder::new()
            .name("rpi-context-live".into())
            .spawn(move || {
                let mut live = Live::default();
                let mut previous = None;
                loop {
                    if live.request.is_some() || !live.recent.is_empty() {
                        if matches!(
                            rx.recv_timeout(Duration::from_secs(1)),
                            Err(mpsc::RecvTimeoutError::Disconnected)
                        ) {
                            break;
                        }
                    } else if rx.recv().is_err() {
                        break;
                    }
                    if let Some(next) = pending.lock().unwrap_or_else(|e| e.into_inner()).take() {
                        live = next;
                    }
                    let frame = live.snapshot(Instant::now());
                    if previous.as_ref() != Some(&frame) && publisher.send(&frame).is_ok() {
                        previous = Some(frame);
                    }
                }
            })?;
        Ok(Self {
            latest,
            wake: Some(tx),
            task: Some(task),
        })
    }
    pub fn publish(&self, live: &Live) {
        *self.latest.lock().unwrap_or_else(|e| e.into_inner()) = Some(live.clone());
        if let Some(wake) = &self.wake {
            let _ = wake.try_send(());
        }
    }
}
impl Drop for Subscription {
    fn drop(&mut self) {
        self.wake.take();
        if let Some(task) = self.task.take() {
            let _ = task.join();
        }
    }
}
