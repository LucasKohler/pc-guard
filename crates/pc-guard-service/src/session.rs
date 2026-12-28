use std::collections::VecDeque;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use pc_guard_modes::session::{SessionJob, SessionJobKind};
use serde_json::Value;

const WORKER_STALE: Duration = Duration::from_secs(8);

#[derive(Default)]
struct SessionInner {
    last_hello: Option<Instant>,
    queue: VecDeque<SessionJob>,
    inflight: Option<SessionJob>,
    completed: Option<(String, Result<Value, String>)>,
    next_id: u64,
    parsec_guests: Vec<String>,
    discord_paused: bool,
    discord_holding: bool,
    discord_apps: Vec<String>,
}

pub struct SessionBroker {
    inner: Mutex<SessionInner>,
    cv: Condvar,
}

impl SessionBroker {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(SessionInner {
                next_id: 1,
                ..SessionInner::default()
            }),
            cv: Condvar::new(),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, SessionInner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn hello(&self) {
        let mut inner = self.lock();
        inner.last_hello = Some(Instant::now());
    }

    pub fn worker_connected(&self) -> bool {
        self.lock()
            .last_hello
            .is_some_and(|at| at.elapsed() < WORKER_STALE)
    }

    pub fn poll_job(&self) -> Option<SessionJob> {
        let mut inner = self.lock();
        inner.last_hello = Some(Instant::now());
        if inner.inflight.is_some() {
            return inner.inflight.clone();
        }
        let job = inner.queue.pop_front()?;
        inner.inflight = Some(job.clone());
        Some(job)
    }

    pub fn complete(&self, job_id: &str, ok: bool, payload: Option<Value>, error: Option<String>) {
        let mut inner = self.lock();
        inner.last_hello = Some(Instant::now());
        if inner
            .inflight
            .as_ref()
            .is_some_and(|job| job.id == job_id)
        {
            inner.inflight = None;
        }
        let result = if ok {
            Ok(payload.unwrap_or(Value::Null))
        } else {
            Err(error.unwrap_or_else(|| "trabalho da sessão falhou".to_string()))
        };
        inner.completed = Some((job_id.to_string(), result));
        self.cv.notify_all();
    }

    pub fn report_parsec(&self, guests: Vec<String>) {
        let mut inner = self.lock();
        inner.last_hello = Some(Instant::now());
        inner.parsec_guests = guests;
    }

    pub fn parsec_guests(&self) -> Vec<String> {
        self.lock().parsec_guests.clone()
    }

    pub fn report_discord(&self, paused: bool, holding: bool, apps: Vec<String>) {
        let mut inner = self.lock();
        inner.last_hello = Some(Instant::now());
        inner.discord_paused = paused;
        inner.discord_holding = holding;
        inner.discord_apps = apps;
    }

    pub fn discord_status(&self) -> (bool, bool, Vec<String>) {
        let inner = self.lock();
        (
            inner.discord_paused,
            inner.discord_holding,
            inner.discord_apps.clone(),
        )
    }

    pub fn submit(&self, kind: SessionJobKind) -> Result<String> {
        if !self.worker_connected() {
            return Err(anyhow!(
                "a bandeja pc-guard-tray precisa estar em execução na sessão do usuário para aplicar trabalho/jogo/parsec"
            ));
        }
        let mut inner = self.lock();
        let id = format!("job-{}", inner.next_id);
        inner.next_id += 1;
        inner.queue.push_back(SessionJob {
            id: id.clone(),
            job: kind,
        });
        Ok(id)
    }

    pub fn submit_and_wait(&self, kind: SessionJobKind, timeout: Duration) -> Result<Value> {
        if !self.worker_connected() {
            return Err(anyhow!(
                "a bandeja pc-guard-tray precisa estar em execução na sessão do usuário para aplicar trabalho/jogo/parsec"
            ));
        }
        let job_id = {
            let mut inner = self.lock();
            let id = format!("job-{}", inner.next_id);
            inner.next_id += 1;
            inner.queue.push_back(SessionJob {
                id: id.clone(),
                job: kind,
            });
            id
        };

        let deadline = Instant::now() + timeout;
        let mut inner = self.lock();
        loop {
            if let Some((done_id, result)) = inner.completed.clone() {
                if done_id == job_id {
                    inner.completed = None;
                    return result.map_err(anyhow::Error::msg);
                }
            }
            let now = Instant::now();
            if now >= deadline {
                inner.queue.retain(|job| job.id != job_id);
                if inner.inflight.as_ref().is_some_and(|job| job.id == job_id) {
                    inner.inflight = None;
                }
                return Err(anyhow!(
                    "tempo esgotado aguardando a bandeja executar o trabalho da sessão do usuário"
                ));
            }
            let wait = deadline.saturating_duration_since(now);
            let (guard, _) = self
                .cv
                .wait_timeout(inner, wait)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            inner = guard;
        }
    }
}

impl Default for SessionBroker {
    fn default() -> Self {
        Self::new()
    }
}
