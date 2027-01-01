//! The connector jobs, on the model of picsou's sidecar Jobs: one bounded queue
//! per site and a single worker, so two syncs of the same site never overlap.
//! The board is pure Rust; the window drives the work on GPUI's background
//! executor and reports progress here, and the snapshots feed the UI.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::Site;

pub type JobId = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobStatus {
    Queued,
    Running,
    Success,
    Failed,
    Canceled,
}

impl JobStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "QUEUED",
            Self::Running => "RUNNING",
            Self::Success => "SUCCESS",
            Self::Failed => "FAILED",
            Self::Canceled => "CANCELED",
        }
    }
}

impl fmt::Display for JobStatus {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(self.as_str())
    }
}

/// One job as the UI shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobSnapshot {
    pub id: JobId,
    pub site: Site,
    pub kind: String,
    pub status: JobStatus,
    /// Done and total steps, when the job reports progress.
    pub progress: Option<(usize, usize)>,
    pub message: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JobError {
    /// The site's queue is full (picsou's RejectedExecutionException).
    Refused(Site),
    /// No job with this identifier.
    Unknown(JobId),
    /// Another job of the same site is already running (single worker).
    Busy(Site),
    /// The job is not in the state the call requires.
    WrongState(JobId),
}

impl fmt::Display for JobError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(site) => write!(
                out,
                "La file des jobs {} est pleine : réessayez quand elle aura avancé.",
                site.label()
            ),
            Self::Unknown(id) => write!(out, "Job {id} inconnu."),
            Self::Busy(site) => write!(
                out,
                "Un job {} tourne déjà : un seul à la fois par site.",
                site.label()
            ),
            Self::WrongState(id) => {
                write!(out, "Le job {id} n’est pas dans l’état attendu.")
            }
        }
    }
}

impl std::error::Error for JobError {}

#[derive(Default)]
struct Inner {
    next_id: JobId,
    jobs: HashMap<JobId, JobSnapshot>,
    queues: HashMap<Site, VecDeque<JobId>>,
    running: HashMap<Site, JobId>,
}

/// The jobs of every site, shared between the window and the workers.
#[derive(Clone, Default)]
pub struct JobBoard {
    inner: Arc<Mutex<Inner>>,
}

impl JobBoard {
    /// How many jobs may wait per site, as picsou's Pool { workers: 1, queue: 100 }.
    pub const QUEUE_CAPACITY: usize = 100;

    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queues a job; refused when the site's queue is full.
    pub fn enqueue(&self, site: Site, kind: impl Into<String>) -> Result<JobId, JobError> {
        let mut inner = self.lock();
        if inner.queues.get(&site).map_or(0, VecDeque::len) >= Self::QUEUE_CAPACITY {
            return Err(JobError::Refused(site));
        }
        inner.next_id += 1;
        let id = inner.next_id;
        inner.jobs.insert(
            id,
            JobSnapshot {
                id,
                site,
                kind: kind.into(),
                status: JobStatus::Queued,
                progress: None,
                message: None,
            },
        );
        inner.queues.entry(site).or_default().push_back(id);
        Ok(id)
    }

    /// Starts the next queued job of the site. Returns `None` when the queue is
    /// empty, and refuses while another job of the site is running.
    pub fn start_next(&self, site: Site) -> Result<Option<JobSnapshot>, JobError> {
        let mut inner = self.lock();
        if inner.running.contains_key(&site) {
            return Err(JobError::Busy(site));
        }
        let Some(id) = inner.queues.get_mut(&site).and_then(VecDeque::pop_front) else {
            return Ok(None);
        };
        {
            let job = inner.jobs.get_mut(&id).ok_or(JobError::Unknown(id))?;
            job.status = JobStatus::Running;
        }
        inner.running.insert(site, id);
        let job = inner.jobs.get(&id).ok_or(JobError::Unknown(id))?;
        Ok(Some(job.clone()))
    }

    /// Reports progress on a running job.
    pub fn progress(&self, id: JobId, done: usize, total: usize) -> Result<(), JobError> {
        let mut inner = self.lock();
        let job = inner.jobs.get_mut(&id).ok_or(JobError::Unknown(id))?;
        if job.status != JobStatus::Running {
            return Err(JobError::WrongState(id));
        }
        job.progress = Some((done, total));
        Ok(())
    }

    /// Ends a running job: `Ok(message)` succeeds, `Err(message)` fails. Either
    /// way the site's worker is freed.
    pub fn finish(&self, id: JobId, outcome: Result<String, String>) -> Result<(), JobError> {
        let mut inner = self.lock();
        let (site, status) = {
            let job = inner.jobs.get(&id).ok_or(JobError::Unknown(id))?;
            (job.site, job.status)
        };
        if status != JobStatus::Running {
            return Err(JobError::WrongState(id));
        }
        let (status, message) = match outcome {
            Ok(message) => (JobStatus::Success, message),
            Err(message) => (JobStatus::Failed, message),
        };
        let job = inner.jobs.get_mut(&id).ok_or(JobError::Unknown(id))?;
        job.status = status;
        job.message = Some(message);
        inner.running.remove(&site);
        Ok(())
    }

    /// Cancels a job still waiting in the queue; a running job cannot be
    /// canceled from the board (its worker checks for cancellation).
    pub fn cancel(&self, id: JobId) -> Result<(), JobError> {
        let mut inner = self.lock();
        let (site, status) = {
            let job = inner.jobs.get(&id).ok_or(JobError::Unknown(id))?;
            (job.site, job.status)
        };
        if status != JobStatus::Queued {
            return Err(JobError::WrongState(id));
        }
        if let Some(queue) = inner.queues.get_mut(&site) {
            queue.retain(|queued| *queued != id);
        }
        let job = inner.jobs.get_mut(&id).ok_or(JobError::Unknown(id))?;
        job.status = JobStatus::Canceled;
        Ok(())
    }

    /// Cancels every job still waiting for a site and returns how many were
    /// removed. Running jobs are left to their cooperative stop checkpoint.
    pub fn cancel_queued(&self, site: Site) -> usize {
        let mut inner = self.lock();
        let ids: Vec<JobId> = inner
            .queues
            .get(&site)
            .map(|queue| queue.iter().copied().collect())
            .unwrap_or_default();
        let count = ids.len();
        for id in ids {
            if let Some(job) = inner.jobs.get_mut(&id) {
                job.status = JobStatus::Canceled;
                job.message = Some("Annulé par l'arrêt de la synchronisation du site.".to_string());
            }
        }
        if let Some(queue) = inner.queues.get_mut(&site) {
            queue.clear();
        }
        count
    }

    pub fn get(&self, id: JobId) -> Option<JobSnapshot> {
        self.lock().jobs.get(&id).cloned()
    }

    /// The site's jobs, most recent first.
    pub fn snapshots(&self, site: Site) -> Vec<JobSnapshot> {
        let inner = self.lock();
        let mut jobs: Vec<JobSnapshot> = inner
            .jobs
            .values()
            .filter(|job| job.site == site)
            .cloned()
            .collect();
        jobs.sort_by_key(|job| std::cmp::Reverse(job.id));
        jobs
    }

    /// The job currently running on the site, if any.
    pub fn running(&self, site: Site) -> Option<JobSnapshot> {
        let inner = self.lock();
        let id = inner.running.get(&site)?;
        inner.jobs.get(id).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_worker_per_site() {
        let board = JobBoard::new();
        let first = board.enqueue(Site::Filae, "comparaison").expect("enqueue");
        let second = board.enqueue(Site::Filae, "recherche").expect("enqueue");
        // Another site has its own worker.
        let other = board.enqueue(Site::Geneanet, "indices").expect("enqueue");

        let started = board
            .start_next(Site::Filae)
            .expect("start")
            .expect("a job");
        assert_eq!(started.id, first);
        assert_eq!(started.status, JobStatus::Running);
        // Single worker: a second Filae job cannot start yet.
        assert_eq!(
            board.start_next(Site::Filae),
            Err(JobError::Busy(Site::Filae))
        );
        // Geneanet's worker is independent.
        assert_eq!(
            board
                .start_next(Site::Geneanet)
                .expect("start")
                .expect("a job")
                .id,
            other
        );

        board
            .finish(first, Ok("3 fiches comparées".to_string()))
            .expect("finish");
        let next = board
            .start_next(Site::Filae)
            .expect("start")
            .expect("a job");
        assert_eq!(next.id, second);
    }

    #[test]
    fn empty_queue_starts_nothing() {
        let board = JobBoard::new();
        assert_eq!(board.start_next(Site::Filae).expect("start"), None);
    }

    #[test]
    fn progress_marks_only_running_jobs() {
        let board = JobBoard::new();
        let id = board.enqueue(Site::Filae, "lot").expect("enqueue");
        assert_eq!(board.progress(id, 1, 10), Err(JobError::WrongState(id)));
        board.start_next(Site::Filae).expect("start");
        board.progress(id, 4, 10).expect("progress");
        assert_eq!(board.get(id).expect("get").progress, Some((4, 10)));
        board.finish(id, Ok("fait".to_string())).expect("finish");
        assert_eq!(board.progress(id, 5, 10), Err(JobError::WrongState(id)));
    }

    #[test]
    fn finish_frees_the_worker_and_records_the_message() {
        let board = JobBoard::new();
        let id = board.enqueue(Site::Geneanet, "indices").expect("enqueue");
        board.start_next(Site::Geneanet).expect("start");
        board
            .finish(id, Err("captcha détecté".to_string()))
            .expect("finish");
        let job = board.get(id).expect("get");
        assert_eq!(job.status, JobStatus::Failed);
        assert_eq!(job.message.as_deref(), Some("captcha détecté"));
        assert_eq!(board.running(Site::Geneanet), None);
        // The worker is free for the next job.
        let next = board.enqueue(Site::Geneanet, "recherche").expect("enqueue");
        assert!(board.start_next(Site::Geneanet).expect("start").is_some());
        board.finish(next, Ok("ok".to_string())).expect("finish");
    }

    #[test]
    fn cancel_takes_a_queued_job_out_of_the_queue() {
        let board = JobBoard::new();
        let id = board.enqueue(Site::Filae, "lot").expect("enqueue");
        board.cancel(id).expect("cancel");
        assert_eq!(board.get(id).expect("get").status, JobStatus::Canceled);
        assert_eq!(board.start_next(Site::Filae).expect("start"), None);
        // A running job cannot be canceled from the board.
        let running = board.enqueue(Site::Filae, "lot").expect("enqueue");
        board.start_next(Site::Filae).expect("start");
        assert_eq!(board.cancel(running), Err(JobError::WrongState(running)));
    }

    #[test]
    fn a_full_queue_refuses_new_jobs() {
        let board = JobBoard::new();
        for index in 0..JobBoard::QUEUE_CAPACITY {
            board
                .enqueue(Site::Filae, format!("lot {index}"))
                .expect("enqueue");
        }
        assert_eq!(
            board.enqueue(Site::Filae, "trop"),
            Err(JobError::Refused(Site::Filae))
        );
        // Another site is not affected.
        assert!(board.enqueue(Site::Geneanet, "indices").is_ok());
    }

    #[test]
    fn snapshots_are_most_recent_first() {
        let board = JobBoard::new();
        let first = board.enqueue(Site::Filae, "a").expect("enqueue");
        let second = board.enqueue(Site::Filae, "b").expect("enqueue");
        board.enqueue(Site::Geneanet, "c").expect("enqueue");
        let snapshots = board.snapshots(Site::Filae);
        assert_eq!(
            snapshots.iter().map(|job| job.id).collect::<Vec<_>>(),
            vec![second, first]
        );
    }

    #[test]
    fn cancel_queued_removes_only_waiting_jobs() {
        let board = JobBoard::new();
        let running = board.enqueue(Site::Filae, "running").expect("enqueue");
        board.start_next(Site::Filae).expect("start");
        let queued = board.enqueue(Site::Filae, "queued").expect("enqueue");
        assert_eq!(board.cancel_queued(Site::Filae), 1);
        assert_eq!(
            board.get(queued).expect("queued").status,
            JobStatus::Canceled
        );
        assert_eq!(
            board.get(running).expect("running").status,
            JobStatus::Running
        );
        assert_eq!(board.running(Site::Filae).expect("running").id, running);
        board.finish(running, Ok("ok".to_string())).expect("finish");
    }

    #[test]
    fn unknown_jobs_are_reported() {
        let board = JobBoard::new();
        assert_eq!(board.get(42), None);
        assert_eq!(board.progress(42, 0, 1), Err(JobError::Unknown(42)));
        assert_eq!(
            board.finish(42, Ok("x".to_string())),
            Err(JobError::Unknown(42))
        );
        assert_eq!(board.cancel(42), Err(JobError::Unknown(42)));
    }
}
