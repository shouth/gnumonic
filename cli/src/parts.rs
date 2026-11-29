// SPDX-License-Identifier: Apache-2.0
//
// The parts of a report's data, compressed as soon as they are made: the
// largest ones (templates', units') are not all held at once before the
// report is written, only their compressed bytes, a few times smaller. They
// are turned into JSON where they are made and compressed by threads of
// their own, so that whatever makes them goes on meanwhile.

use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use anyhow::{Result, anyhow};
use serde::Serialize;

/// How many parts may wait, as JSON, to be compressed.
const WAITING: usize = 64;

type Made = Arc<Mutex<Result<Vec<(String, Vec<u8>)>>>>;

/// Where parts go to be compressed, as long as they may.
type ToCompress = Mutex<Option<SyncSender<(String, Vec<u8>)>>>;

/// Parts made so far: their names and gzip-compressed JSON, or what went
/// wrong making one.
pub struct Parts {
    to_compress: ToCompress,
    workers: Mutex<Vec<JoinHandle<()>>>,
    made: Made,
}

impl Default for Parts {
    fn default() -> Self {
        let (send, receive) = sync_channel::<(String, Vec<u8>)>(WAITING);
        let receive = Arc::new(Mutex::new(receive));
        let made: Made = Arc::new(Mutex::new(Ok(Vec::new())));
        let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        let workers = (0..threads)
            .map(|_| {
                let (receive, made) = (Arc::clone(&receive), Arc::clone(&made));
                std::thread::spawn(move || {
                    loop {
                        let next = receive.lock().unwrap().recv();
                        let Ok((name, json)) = next else { return };
                        let data = gzip(&json);
                        let mut made = made.lock().unwrap();
                        match (made.as_mut(), data) {
                            (Ok(list), Ok(data)) => list.push((name, data)),
                            (Ok(_), Err(e)) => {
                                *made = Err(e.context(format!("cannot write the part {name}")))
                            }
                            (Err(_), _) => {}
                        }
                        crate::progress::tick();
                    }
                })
            })
            .collect();
        Parts {
            to_compress: Mutex::new(Some(send)),
            workers: Mutex::new(workers),
            made,
        }
    }
}

impl Parts {
    /// Puts `value` as the part `name`, to be compressed; from any thread.
    pub fn put(&self, name: String, value: &impl Serialize) {
        let json = match serde_json::to_vec(value) {
            Ok(json) => json,
            Err(e) => {
                let mut made = self.made.lock().unwrap();
                if made.is_ok() {
                    *made = Err(anyhow!(e).context(format!("cannot write the part {name}")));
                }
                return;
            }
        };
        // Clone the sender, so that waiting for room does not hold the lock.
        let send = self.to_compress.lock().unwrap().clone();
        if let Some(send) = send {
            let _ = send.send((name, json));
        }
    }

    /// The parts, once all are compressed, or the first thing that went wrong.
    pub fn finish(&self) -> Result<Vec<(String, Vec<u8>)>> {
        drop(self.to_compress.lock().unwrap().take());
        for worker in self.workers.lock().unwrap().drain(..) {
            if let Err(panic) = worker.join() {
                std::panic::resume_unwind(panic);
            }
        }
        std::mem::replace(&mut *self.made.lock().unwrap(), Ok(Vec::new()))
    }
}

impl Drop for Parts {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

/// Gzip of JSON.
fn gzip(json: &[u8]) -> Result<Vec<u8>> {
    use std::io::Write;
    let mut encoder = flate2::write::GzEncoder::new(
        Vec::with_capacity(json.len() / 4),
        flate2::Compression::default(),
    );
    encoder.write_all(json)?;
    Ok(encoder.finish()?)
}
