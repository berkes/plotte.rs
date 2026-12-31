use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;

use crossbeam_channel::{unbounded, Receiver, Sender, TryRecvError};

use crate::gcode_queue::{GcodeEntry, GcodeQueue};

const WORKER_COUNT: usize = 2;

#[derive(Clone)]
struct LoadBatch {
    id: u64,
    paths: Vec<PathBuf>,
    width: f64,
    height: f64,
}

#[derive(Clone)]
struct Reload {
    request_id: u64,
    entry_id: u64,
    path: PathBuf,
    width: f64,
    height: f64,
}

enum Work {
    Batch(LoadBatch),
    Reload(Reload),
}

struct LoadedBatch {
    id: u64,
    entries: Vec<GcodeEntry>,
}

struct LoadedReload {
    request_id: u64,
    entry_id: u64,
    entry: Box<GcodeEntry>,
}

enum Completion {
    Batch(LoadedBatch),
    Reload(LoadedReload),
}

pub(crate) struct GcodeLoading {
    work_sender: Sender<Work>,
    work_receiver: Receiver<Work>,
    result_receiver: Receiver<Completion>,
    workers_started: bool,
    next_batch_id: u64,
    next_reload_id: u64,
    batch_order: VecDeque<u64>,
    pending_batches: BTreeMap<u64, LoadBatch>,
    ready_batches: BTreeMap<u64, Vec<GcodeEntry>>,
    reloads: BTreeMap<u64, Reload>,
}

impl Default for GcodeLoading {
    fn default() -> Self {
        let (work_sender, work_receiver) = unbounded();
        let (_, result_receiver) = unbounded();
        Self {
            work_sender,
            work_receiver,
            result_receiver,
            workers_started: false,
            next_batch_id: 0,
            next_reload_id: 0,
            batch_order: VecDeque::new(),
            pending_batches: BTreeMap::new(),
            ready_batches: BTreeMap::new(),
            reloads: BTreeMap::new(),
        }
    }
}

impl GcodeLoading {
    fn start_workers(&mut self) {
        if self.workers_started {
            return;
        }
        let (result_sender, result_receiver) = unbounded();
        self.result_receiver = result_receiver;
        for _ in 0..WORKER_COUNT {
            let work_receiver = self.work_receiver.clone();
            let result_sender = result_sender.clone();
            std::thread::spawn(move || {
                while let Ok(work) = work_receiver.recv() {
                    let completion = match work {
                        Work::Batch(batch) => {
                            let entries = batch
                                .paths
                                .iter()
                                .map(|path| GcodeEntry::read(path, batch.width, batch.height))
                                .collect();
                            Completion::Batch(LoadedBatch {
                                id: batch.id,
                                entries,
                            })
                        }
                        Work::Reload(reload) => {
                            let entry = GcodeEntry::read(&reload.path, reload.width, reload.height);
                            Completion::Reload(LoadedReload {
                                request_id: reload.request_id,
                                entry_id: reload.entry_id,
                                entry: Box::new(entry),
                            })
                        }
                    };
                    if result_sender.send(completion).is_err() {
                        break;
                    }
                }
            });
        }
        self.workers_started = true;
    }

    pub(crate) fn start_batch(
        &mut self,
        paths: Vec<PathBuf>,
        width: f64,
        height: f64,
    ) -> Result<(), String> {
        if paths.is_empty() {
            return Ok(());
        }
        self.start_workers();
        self.next_batch_id += 1;
        let batch = LoadBatch {
            id: self.next_batch_id,
            paths,
            width,
            height,
        };
        let id = batch.id;
        self.batch_order.push_back(id);
        self.pending_batches.insert(id, batch.clone());
        if let Err(error) = self.work_sender.send(Work::Batch(batch)) {
            self.batch_order.retain(|pending| *pending != id);
            self.pending_batches.remove(&id);
            return Err(error.to_string());
        }
        Ok(())
    }

    pub(crate) fn start_reload(
        &mut self,
        queue: &mut GcodeQueue,
        index: usize,
    ) -> Result<(), String> {
        let (entry_id, path, width, height) = queue.reload_target(index)?;
        self.start_workers();
        self.next_reload_id += 1;
        let request_id = self.next_reload_id;
        queue.set_reloading(entry_id, true);
        let reload = Reload {
            request_id,
            entry_id,
            path,
            width,
            height,
        };
        self.reloads.insert(request_id, reload.clone());
        if let Err(error) = self.work_sender.send(Work::Reload(reload)) {
            self.reloads.remove(&request_id);
            queue.set_reloading(entry_id, false);
            return Err(error.to_string());
        }
        Ok(())
    }

    pub(crate) fn poll(&mut self, queue: &mut GcodeQueue) {
        loop {
            match self.result_receiver.try_recv() {
                Ok(Completion::Batch(loaded)) => self.complete_batch(loaded),
                Ok(Completion::Reload(loaded)) => self.complete_reload(queue, loaded),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.fail_pending(queue);
                    break;
                }
            }
        }
        self.append_ready(queue);
    }

    fn complete_batch(&mut self, loaded: LoadedBatch) {
        if self.pending_batches.contains_key(&loaded.id) {
            self.ready_batches.insert(loaded.id, loaded.entries);
        }
    }

    fn complete_reload(&mut self, queue: &mut GcodeQueue, loaded: LoadedReload) {
        if self
            .reloads
            .remove(&loaded.request_id)
            .is_some_and(|pending| pending.entry_id == loaded.entry_id)
        {
            queue.replace(loaded.entry_id, *loaded.entry);
        }
    }

    fn append_ready(&mut self, queue: &mut GcodeQueue) {
        while let Some(id) = self.batch_order.front().copied() {
            let Some(entries) = self.ready_batches.remove(&id) else {
                break;
            };
            self.batch_order.pop_front();
            self.pending_batches.remove(&id);
            for entry in entries {
                queue.push(entry);
            }
        }
    }

    fn fail_pending(&mut self, queue: &mut GcodeQueue) {
        while let Some(id) = self.batch_order.pop_front() {
            let entries = self.ready_batches.remove(&id).unwrap_or_else(|| {
                self.pending_batches
                    .get(&id)
                    .map(|batch| {
                        batch
                            .paths
                            .iter()
                            .map(|path| {
                                GcodeEntry::error(
                                    path,
                                    batch.width,
                                    batch.height,
                                    "G-code worker stopped",
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            });
            for entry in entries {
                queue.push(entry);
            }
        }
        self.pending_batches.clear();
        self.ready_batches.clear();
        for (_, reload) in std::mem::take(&mut self.reloads) {
            let entry = GcodeEntry::error(
                &reload.path,
                reload.width,
                reload.height,
                "G-code worker stopped",
            );
            queue.replace(reload.entry_id, entry);
        }
    }

    pub(crate) fn is_loading(&self) -> bool {
        !self.batch_order.is_empty() || !self.reloads.is_empty()
    }

    pub(crate) fn cancel_reload(&mut self, entry_id: u64) {
        self.reloads
            .retain(|_, pending| pending.entry_id != entry_id);
    }

    pub(crate) fn cancel(&mut self) {
        self.batch_order.clear();
        self.pending_batches.clear();
        self.ready_batches.clear();
        self.reloads.clear();
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn entry(name: &str) -> GcodeEntry {
        GcodeEntry::read(Path::new(name), 100.0, 100.0)
    }

    fn valid_entry(name: &str) -> GcodeEntry {
        let path =
            std::env::temp_dir().join(format!("plotte-rs-worker-{}-{name}", std::process::id()));
        std::fs::write(&path, "G21\nG90\nG1 X10 Y-10 F100\n").expect("write valid fixture");
        let entry = GcodeEntry::read(&path, 100.0, 100.0);
        std::fs::remove_file(path).expect("remove valid fixture");
        entry
    }

    #[test]
    fn later_batch_waits_for_earlier_batch() {
        let mut loading = GcodeLoading {
            workers_started: true,
            ..GcodeLoading::default()
        };
        loading
            .start_batch(vec![PathBuf::from("first.gcode")], 100.0, 100.0)
            .expect("start first batch");
        loading
            .start_batch(vec![PathBuf::from("second.gcode")], 100.0, 100.0)
            .expect("start second batch");
        let first = loading.batch_order[0];
        let second = loading.batch_order[1];
        let mut queue = GcodeQueue::default();

        loading.complete_batch(LoadedBatch {
            id: second,
            entries: vec![entry("second.gcode")],
        });
        loading.append_ready(&mut queue);
        assert!(queue.entries().is_empty());

        loading.complete_batch(LoadedBatch {
            id: first,
            entries: vec![entry("first.gcode")],
        });
        loading.append_ready(&mut queue);

        let names = queue
            .entries()
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, ["first.gcode", "second.gcode"]);
        assert_eq!(queue.active_index(), Some(0));
        assert!(!loading.is_loading());
    }

    #[test]
    fn clear_ignores_a_late_batch() {
        let mut loading = GcodeLoading {
            workers_started: true,
            ..GcodeLoading::default()
        };
        loading
            .start_batch(vec![PathBuf::from("pending.gcode")], 100.0, 100.0)
            .expect("start batch");
        let id = loading.batch_order[0];
        let mut queue = GcodeQueue::default();

        loading.cancel();
        queue.clear();
        loading.complete_batch(LoadedBatch {
            id,
            entries: vec![entry("pending.gcode")],
        });
        loading.append_ready(&mut queue);

        assert!(queue.entries().is_empty());
        assert!(!loading.is_loading());
    }

    #[test]
    fn delete_ignores_a_late_reload() {
        let mut queue = GcodeQueue::default();
        queue.push(entry("original.gcode"));
        let entry_id = queue.entry_id(0).expect("entry ID");
        let mut loading = GcodeLoading {
            workers_started: true,
            ..GcodeLoading::default()
        };
        loading.start_reload(&mut queue, 0).expect("start reload");
        let request_id = loading.next_reload_id;

        loading.cancel_reload(entry_id);
        queue.delete(0).expect("delete entry");
        loading.complete_reload(
            &mut queue,
            LoadedReload {
                request_id,
                entry_id,
                entry: Box::new(entry("replacement.gcode")),
            },
        );

        assert!(queue.entries().is_empty());
        assert!(!loading.is_loading());
    }

    #[test]
    fn stopped_workers_become_visible_errors() {
        let mut queue = GcodeQueue::default();
        queue.push(valid_entry("original.gcode"));
        assert_eq!(
            queue.entries()[0].state,
            crate::gcode_queue::EntryState::Ready
        );
        let mut loading = GcodeLoading {
            workers_started: true,
            ..GcodeLoading::default()
        };
        loading
            .start_batch(vec![PathBuf::from("pending.gcode")], 100.0, 100.0)
            .expect("start batch");
        loading.start_reload(&mut queue, 0).expect("start reload");

        loading.fail_pending(&mut queue);

        assert!(!loading.is_loading());
        assert_eq!(queue.entries().len(), 2);
        for entry in queue.entries() {
            assert_eq!(entry.state, crate::gcode_queue::EntryState::Error);
            assert!(entry.program.diagnostics[0]
                .message
                .contains("worker stopped"));
            assert!(!entry.reloading);
        }
    }

    #[test]
    fn clear_ignores_a_late_reload() {
        let mut queue = GcodeQueue::default();
        queue.push(entry("original.gcode"));
        let entry_id = queue.entry_id(0).expect("entry ID");
        let mut loading = GcodeLoading {
            workers_started: true,
            ..GcodeLoading::default()
        };
        loading.start_reload(&mut queue, 0).expect("start reload");
        let request_id = loading.next_reload_id;

        loading.cancel();
        queue.clear();
        loading.complete_reload(
            &mut queue,
            LoadedReload {
                request_id,
                entry_id,
                entry: Box::new(entry("replacement.gcode")),
            },
        );

        assert!(queue.entries().is_empty());
        assert!(!loading.is_loading());
    }
}
