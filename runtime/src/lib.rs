//! Shared in-process scheduling and restart-safe job records for all frontends.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{Semaphore, watch};
use workbench_core::*;
mod command;
mod store;
pub use command::Command;
pub use store::lookup;
use store::{Input, Record};

const POLL: Duration = Duration::from_millis(50);
#[derive(Clone)]
pub struct Scheduler(Arc<Pool>);
struct Pool {
    heavy: Arc<Semaphore>,
    probe: Semaphore,
    reads: Arc<Semaphore>,
    capacity: Arc<Semaphore>,
    active: Mutex<HashMap<String, Cancel>>,
    checks: Mutex<HashMap<String, Flight>>,
}
#[derive(Clone)]
enum CheckState {
    Queued,
    Running,
    Done(Arc<Reply>),
}
struct Flight {
    cancel: Cancel,
    subscribers: usize,
    result: watch::Receiver<CheckState>,
}

pub struct Ticket {
    pub queued: Reply,
    pub updates: watch::Receiver<Reply>,
}
impl Ticket {
    pub async fn wait(mut self) -> Result<Reply> {
        loop {
            let r = self.updates.borrow_and_update().clone();
            if !matches!(r.execution.as_str(), "running" | "queued") {
                return Ok(r);
            }
            self.updates
                .changed()
                .await
                .context("interrupted: scheduler stopped")?;
        }
    }
}
impl Default for Scheduler {
    fn default() -> Self {
        Self::new(1, 16)
    }
}

async fn cancelled(token: &Cancel) {
    while !token.stopped() {
        tokio::time::sleep(POLL).await
    }
}
impl Scheduler {
    pub fn new(jobs: usize, capacity: usize) -> Self {
        Self(Arc::new(Pool {
            heavy: Arc::new(Semaphore::new(jobs.clamp(1, 8))),
            reads: Arc::new(Semaphore::new(2)),
            probe: Semaphore::new(1),
            capacity: Arc::new(Semaphore::new(capacity.clamp(1, 64))),
            active: Mutex::default(),
            checks: Mutex::default(),
        }))
    }
    pub async fn engine_slot(&self) -> Result<tokio::sync::OwnedSemaphorePermit> {
        Ok(self.0.heavy.clone().acquire_owned().await?)
    }
    pub fn stop_all(&self) {
        for token in self.0.active.lock().unwrap().values() {
            token.stop()
        }
    }
    pub async fn shutdown(&self) {
        self.stop_all();
        while !self.0.active.lock().unwrap().is_empty() {
            tokio::time::sleep(POLL).await
        }
    }
    pub fn submit(
        &self,
        job: Job,
        path: PathBuf,
        revision: String,
        root: Option<PathBuf>,
        command: Command,
    ) -> Result<Ticket> {
        let permit = self
            .0
            .capacity
            .clone()
            .try_acquire_owned()
            .context("queue_full: retry later")?;
        let started = Instant::now();
        let fingerprint = hash(serde_json::to_vec(&(&path, &revision, &command))?);
        let input = Input {
            source: path.clone(),
            revision: revision.clone(),
            tool: command.name().into(),
            fingerprint,
            submitted_ms: SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64,
        };
        let mut queued = Reply::new(
            Some(&revision),
            json!({"job_id":job.id,"tool":command.name()}),
        );
        queued.execution = "queued".into();
        queued.freshness = None;
        let record = Record::new(&job, &input, &queued)?;
        let (events, updates) = watch::channel(queued.clone());
        let this = self.clone();
        let active_key = hash(serde_json::to_vec(&(&job.out, &job.id))?);
        this.0
            .active
            .lock()
            .unwrap()
            .insert(active_key.clone(), job.cancel.clone());
        tokio::spawn(async move {
            let task = async {
                let read = tokio::select! {
                    _=cancelled(&job.cancel)=>anyhow::bail!("cancelled: queued job stopped"),
                    slot=this.0.reads.clone().acquire_owned()=>slot?,
                };
                let p = tokio::select! {
                    _=cancelled(&job.cancel)=>anyhow::bail!("cancelled: queued job stopped"),
                    result=tokio::task::spawn_blocking(move || {
                        let _read = read;
                        if let Some(r)=&root {
                            let source=resolve(&inside(r,&path)?)?;
                            ensure!(source.starts_with(r),"outside_root: invalid project");
                            Project::open(source)
                        }else{Project::open(path)}
                    })=>Arc::new(result??),
                };
                p.verify(Some(&revision))?;
                job.cancel.check()?;
                let engine = if command.light() || matches!(command, Command::Simulate { .. }) {
                    None
                } else {
                    // A cold probe starts CLI processes and populates the shared capability cache.
                    let _probe = tokio::select! {
                        _ = cancelled(&job.cancel) => anyhow::bail!("cancelled: engine probe skipped"),
                        slot = this.0.probe.acquire() => slot?,
                    };
                    Some(Engine::detect().await?)
                };
                let running = || -> Result<()> {
                    let mut reply = events.borrow().clone();
                    reply.execution = "running".into();
                    reply.data["queue_ms"] = json!(started.elapsed().as_millis());
                    record.save(&reply)?;
                    events.send_replace(reply);
                    Ok(())
                };
                if let Command::Checks { checks, profile } = &command {
                    let mut normalized = checks.clone();
                    normalized.sort();
                    let key = hash(serde_json::to_vec(&(
                        &p.id,
                        &p.revision,
                        normalized,
                        profile,
                        &engine,
                        &job.out,
                        job.timeout,
                        job.cache,
                    ))?);
                    return this.shared(key, p, &job, command, engine, running).await;
                }
                let resource = if command.light() {
                    &this.0.reads
                } else {
                    &this.0.heavy
                };
                let _slot = tokio::select! {
                    _=cancelled(&job.cancel)=>anyhow::bail!("cancelled: queued job stopped"),
                    slot=resource.acquire()=>slot?,
                };
                running()?;
                command.execute(&p, &job, engine.as_ref()).await
            };
            let mut result = task.await.unwrap_or_else(|e| Reply::error(&e));
            result.data["job_id"] = json!(job.id);
            result.data["tool"] = json!(input.tool);
            result.data["elapsed_ms"] = json!(started.elapsed().as_millis());
            result.data["queue_ms"] = events.borrow().data["queue_ms"].clone();
            result.revision.get_or_insert(input.revision);
            if let Err(e) = record.save(&result) {
                result = Reply::error(&e)
            }
            drop(record);
            drop(permit);
            this.0.active.lock().unwrap().remove(&active_key);
            events.send_replace(result);
        });
        Ok(Ticket { queued, updates })
    }
    pub async fn run(&self, p: &Project, job: Job, command: Command) -> Result<Reply> {
        self.submit(job, p.source.clone(), p.revision.clone(), None, command)?
            .wait()
            .await
    }

    // Read-only checks may share a process. Each caller owns a separate durable
    // ticket. The last cancelled subscriber stops the underlying process.
    async fn shared(
        &self,
        key: String,
        p: Arc<Project>,
        job: &Job,
        command: Command,
        engine: Option<Engine>,
        running: impl FnOnce() -> Result<()>,
    ) -> Result<Reply> {
        let (mut rx, shared) = {
            let mut checks = self.0.checks.lock().unwrap();
            if let Some(f) = checks.get_mut(&key).filter(|f| f.subscribers > 0) {
                f.subscribers += 1;
                (f.result.clone(), true)
            } else {
                let (tx, rx) = watch::channel(CheckState::Queued);
                let mut work = job.clone();
                work.cancel = Cancel::default();
                checks.insert(
                    key.clone(),
                    Flight {
                        cancel: work.cancel.clone(),
                        subscribers: 1,
                        result: rx.clone(),
                    },
                );
                let this = self.clone();
                let k = key.clone();
                let worker = rx.clone();
                tokio::spawn(async move {
                    let result=async {
                        let _permit=tokio::select!{
                            _=cancelled(&work.cancel)=>anyhow::bail!("cancelled: queued check stopped"),
                            slot=this.0.heavy.acquire()=>slot?,
                        };
                        tx.send_replace(CheckState::Running);
                        command.execute(&p,&work,engine.as_ref()).await
                    }.await.unwrap_or_else(|e|Reply::error(&e));
                    let mut flights = this.0.checks.lock().unwrap();
                    if flights
                        .get(&k)
                        .is_some_and(|f| f.result.same_channel(&worker))
                    {
                        flights.remove(&k);
                    }
                    tx.send_replace(CheckState::Done(Arc::new(result)));
                });
                (rx, false)
            }
        };
        let mut start = Some(running);
        loop {
            match rx.borrow_and_update().clone() {
                CheckState::Queued => {}
                CheckState::Running => {
                    if let Some(begin) = start.take() {
                        begin()?;
                    }
                }
                CheckState::Done(reply) => {
                    let mut result = (*reply).clone();
                    result.data["coalesced"] = json!(shared);
                    return Ok(result);
                }
            }
            tokio::select! {
                _=cancelled(&job.cancel)=>{
                    let last={
                        let mut flights=self.0.checks.lock().unwrap();
                        if let Some(f)=flights.get_mut(&key).filter(|f|f.result.same_channel(&rx)) {
                            f.subscribers-=1;
                            if f.subscribers==0 {f.cancel.stop();true}else{false}
                        }else{false}
                    };
                    if last {
                        while rx.changed().await.is_ok(){
                            if matches!(*rx.borrow(), CheckState::Done(_)) { break }
                        }
                    }
                    anyhow::bail!("cancelled: check subscription stopped")
                }
                result=rx.changed()=>result.context("interrupted: check worker stopped")?,
            }
        }
    }
}

#[cfg(test)]
mod tests;
