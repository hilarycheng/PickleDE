use picklede_viewer::{compare::*, search::*, *};
use std::{
    io,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{Receiver, SyncSender, sync_channel},
    },
};

pub enum Task {
    Find(Pattern, bool),
    Line(u64),
    Difference(bool),
    Tree(usize, bool, String, String),
    Align(review::Options, usize, Option<(PathBuf, Stamp)>),
    All(Pattern),
    Bracket,
    Position,
}
pub enum Answer {
    Offset(Option<u64>),
    Plan(review::Plan),
    Results(Vec<u64>),
    Position(u64, usize, usize),
    Entries(Vec<(PathBuf, Status)>, bool),
}
pub struct Job {
    pub a: PathBuf,
    pub b: PathBuf,
    pub at: u64,
    pub encoding: Encoding,
    pub stamp: Option<Stamp>,
    pub other: Option<Stamp>,
    pub task: Task,
}
pub struct Pending {
    pub response: Receiver<Result<Answer>>,
    pub progress: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
type Work = Box<dyn FnOnce() + Send>;
pub struct Worker {
    slot: Arc<Mutex<Option<Work>>>,
    wake: SyncSender<()>,
}
impl Worker {
    pub fn new() -> Self {
        let (wake, rx) = sync_channel(1);
        let slot: Arc<Mutex<Option<Work>>> = Arc::default();
        let queue = slot.clone();
        std::thread::spawn(move || {
            while rx.recv().is_ok() {
                let task = queue.lock().unwrap().take();
                if let Some(run) = task {
                    run();
                }
            }
        });
        Self { slot, wake }
    }
    pub fn submit(&self, job: Job) -> Pending {
        let (send, response) = sync_channel(1);
        let progress = Arc::new(AtomicU64::new(job.at));
        let stop = Arc::new(AtomicBool::new(false));
        let pending = Pending {
            response,
            progress: progress.clone(),
            stop: stop.clone(),
        };
        let work = move || {
            let _ = send.send(job.run(|offset| {
                if stop.load(Ordering::Relaxed) {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                progress.store(offset, Ordering::Relaxed);
                Ok(())
            }));
        };
        self.slot.lock().unwrap().replace(Box::new(work));
        let _ = self.wake.try_send(());
        pending
    }
}
impl Job {
    fn run(self, step: impl Fn(u64) -> Result<()>) -> Result<Answer> {
        step(self.at)?;
        if let Task::Tree(skip, changes, include, exclude) = self.task {
            let include = review::globs(&include)?;
            let exclude = review::globs(&exclude)?;
            let mut entries = Vec::new();
            let mut count = 0;
            let result = tree(
                &self.a,
                &self.b,
                || step(0),
                |path, status| {
                    if changes && status == Status::Equal
                        || !review::path_matches(path, &include, &exclude)
                    {
                        return Ok(());
                    }
                    count += 1;
                    if count > skip {
                        if entries.len() >= ROWS {
                            return Err(io::ErrorKind::WouldBlock.into());
                        }
                        entries.push((path.to_owned(), status));
                    }
                    Ok(())
                },
            );
            let more = matches!(&result,Err(e) if e.kind()==io::ErrorKind::WouldBlock&&entries.len()==ROWS);
            if !more {
                result?
            }
            return Ok(Answer::Entries(entries, more));
        }
        let open = |path: &PathBuf, expected: Option<Stamp>| -> Result<Source> {
            let file = Source::open(path)?;
            if Some(&file.stamp) != expected.as_ref() {
                return Err(invalid("File changed. Refresh to restart."));
            }
            Ok(file)
        };
        let mut a = open(&self.a, self.stamp)?;
        let result = match self.task {
            Task::Find(p, rev) => find(&mut a, &p, self.at, rev, step)?,
            Task::Line(n) => line(&mut a, self.encoding, n, step)?,
            Task::Difference(rev) => {
                difference(&mut a, &mut open(&self.b, self.other)?, self.at, rev, step)?
            }
            Task::All(p) => return Ok(Answer::Results(all(&mut a, &p, step)?)),
            Task::Bracket => review::bracket(&mut a, self.encoding, self.at, step)?,
            Task::Position => {
                let (line, col) = review::position(&mut a, self.encoding, self.at, step)?;
                return Ok(Answer::Position(self.at, line, col));
            }
            Task::Align(options, cols, extra) => {
                let mut b = open(&self.b, self.other)?;
                let mut c = extra.map(|(p, s)| open(&p, Some(s))).transpose()?;
                let mut files = vec![&mut a, &mut b];
                if let Some(f) = c.as_mut() {
                    files.push(f)
                }
                return Ok(Answer::Plan(review::align(
                    &mut files,
                    self.encoding,
                    &options,
                    cols,
                    step,
                )?));
            }
            Task::Tree(..) => unreachable!(),
        };
        Ok(Answer::Offset(result))
    }
}
