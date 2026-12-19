//! Connections: one serialized writer thread plus a small pool of readers.

use super::error::StoreError;
use parking_lot::Mutex;
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// Open a connection with the store's pragmas applied.
pub(crate) fn open_connection(path: &Path) -> Result<Connection, StoreError> {
    let connection = Connection::open(path)?;
    connection.busy_timeout(Duration::from_millis(5_000))?;
    // WAL is persistent in the file; setting it on every connection is cheap
    // and makes a freshly created database switch immediately.
    let _: String = connection.query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
    connection.execute_batch(
        "PRAGMA synchronous=NORMAL;
         PRAGMA foreign_keys=ON;
         PRAGMA temp_store=MEMORY;
         PRAGMA wal_autocheckpoint=1000;",
    )?;
    Ok(connection)
}

type Job = Box<dyn FnOnce(&mut Connection) + Send + 'static>;

/// Owns the single writing connection and the thread that drains its queue.
pub(crate) struct Writer {
    sender: Sender<Job>,
    handle: Mutex<Option<JoinHandle<()>>>,
}

impl Writer {
    pub(crate) fn spawn(path: PathBuf) -> Result<Self, StoreError> {
        let (sender, receiver): (Sender<Job>, Receiver<Job>) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), StoreError>>();
        let handle = thread::Builder::new()
            .name("pdxnext-store-writer".to_string())
            .spawn(move || {
                let mut connection = match open_connection(&path) {
                    Ok(connection) => {
                        let _ = ready_tx.send(Ok(()));
                        connection
                    }
                    Err(error) => {
                        let _ = ready_tx.send(Err(error));
                        return;
                    }
                };
                while let Ok(job) = receiver.recv() {
                    job(&mut connection);
                }
                let _ = connection.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
            })?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                sender,
                handle: Mutex::new(Some(handle)),
            }),
            Ok(Err(error)) => {
                let _ = handle.join();
                Err(error)
            }
            Err(_) => {
                let _ = handle.join();
                Err(StoreError::WorkerClosed)
            }
        }
    }

    /// Run `job` on the writer thread and wait for its result.
    pub(crate) fn submit<T, F>(&self, job: F) -> Result<T, StoreError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T, StoreError> + Send + 'static,
    {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.sender
            .send(Box::new(move |connection| {
                let _ = reply_tx.send(job(connection));
            }))
            .map_err(|_| StoreError::WorkerClosed)?;
        reply_rx.recv().map_err(|_| StoreError::WorkerClosed)?
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        // Dropping the sender lets the thread leave `recv`, checkpoint and exit.
        let handle = self.handle.lock().take();
        // The sender field is dropped after this, so the thread only exits
        // once this Drop completes. Joining here would deadlock; the thread is
        // detached and exits on its own.
        drop(handle);
    }
}

/// Reusable read connections. Writers never come from this pool.
pub(crate) struct ReaderPool {
    path: PathBuf,
    idle: Mutex<Vec<Connection>>,
    max_idle: usize,
}

impl ReaderPool {
    pub(crate) fn new(path: PathBuf, max_idle: usize) -> Self {
        Self {
            path,
            idle: Mutex::new(Vec::new()),
            max_idle: max_idle.max(1),
        }
    }

    pub(crate) fn with<T>(
        &self,
        body: impl FnOnce(&Connection) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let connection = match self.idle.lock().pop() {
            Some(connection) => connection,
            None => open_connection(&self.path)?,
        };
        let result = body(&connection);
        let mut idle = self.idle.lock();
        if idle.len() < self.max_idle {
            idle.push(connection);
        }
        result
    }
}
