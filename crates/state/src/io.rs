//! Shared async runtime for `state`: network calls and blocking work run on
//! tokio with a small, fixed thread budget, and every load follows the
//! canonical [`Io::load`] pattern so results apply on the entity's thread.

use std::sync::Arc;
use std::time::Duration;

use gpui::{App, Context, Global, Task};
use tokio::runtime::Runtime;
use tokio::task::JoinHandle;

/// Worker threads for the tokio runtime. The work here is network calls and
/// the JSON they answer with, never a long computation, so one worker per
/// core buys nothing and costs a stack and an allocator arena each.
const WORKERS: usize = 4;
/// The ceiling on blocking threads, which is where the SQLite reads go. The
/// default of 512 threads would sit idle behind the connection pool anyway.
const BLOCKING: usize = 8;
/// How long an idle blocking thread lingers before it exits. A burst of cache
/// reads should not leave its threads parked for the default ten seconds.
const LINGER: Duration = Duration::from_secs(2);

/// The shared runtime for network and blocking work in state.
#[derive(Clone)]
pub struct Io {
    runtime: Arc<Runtime>,
}

impl Global for Io {}

impl Io {
    pub fn new() -> anyhow::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(WORKERS)
            .max_blocking_threads(BLOCKING)
            .thread_keep_alive(LINGER)
            .thread_name("anilist-io")
            .enable_all()
            .build()?;
        Ok(Self {
            runtime: Arc::new(runtime),
        })
    }

    pub fn global(cx: &App) -> Self {
        cx.global::<Self>().clone()
    }

    pub fn handle(&self) -> tokio::runtime::Handle {
        self.runtime.handle().clone()
    }

    pub fn spawn<F>(&self, future: F) -> JoinHandle<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        self.runtime.spawn(future)
    }

    pub fn spawn_blocking<F, R>(&self, func: F) -> JoinHandle<R>
    where
        F: FnOnce() -> R + Send + 'static,
        R: Send + 'static,
    {
        self.runtime.spawn_blocking(func)
    }

    /// A real-time delay as a spawned tokio task. The repeating loops a poller
    /// runs await this between ticks, so the wait runs on the shared runtime
    /// the way every other wait here does — never on the UI executor's clock.
    pub fn sleep(&self, delay: Duration) -> JoinHandle<()> {
        self.runtime
            .spawn(async move { tokio::time::sleep(delay).await })
    }

    /// Loads on tokio and applies the result on the entity's thread. The
    /// caller retains the task; dropping it cancels the load before apply
    /// **and** aborts the tokio task running the work — otherwise a
    /// cancelled load (a cancelled sign-in, say) would keep its network
    /// work, and any listener it holds, running to completion.
    pub fn load<E: 'static, T: Send + 'static>(
        &self,
        work: impl Future<Output = anyhow::Result<T>> + Send + 'static,
        apply: impl FnOnce(&mut E, anyhow::Result<T>, &mut Context<E>) + 'static,
        cx: &mut Context<E>,
    ) -> Task<()> {
        let io = self.clone();
        cx.spawn(async move |this, cx| {
            // The guard aborts the tokio task if this outer future is
            // dropped while it runs; on the normal path the work has
            // already finished and the abort is a no-op.
            let handle = io.spawn(work);
            let _guard = AbortOnDrop(handle.abort_handle());
            let loaded = join(handle).await;
            this.update(cx, |this, cx| apply(this, loaded, cx)).ok();
        })
    }
}

/// Aborts the tokio task it guards when dropped. Lives inside the gpui
/// task's future, so a gpui `Task` dropped by the caller cancels the
/// underlying tokio work instead of leaving it detached.
struct AbortOnDrop(tokio::task::AbortHandle);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Flattens a spawned task's result, turning a cancelled or panicked task
/// into an error the apply step can store.
pub(crate) async fn join<T>(handle: JoinHandle<anyhow::Result<T>>) -> anyhow::Result<T> {
    handle
        .await
        .map_err(|error| anyhow::anyhow!("the task did not finish: {error}"))?
}

/// Runs synchronous work on the blocking pool and flattens the result the
/// same way [`join`] does. Every storage call goes through this.
pub(crate) async fn blocking<T, F>(io: &Io, work: F) -> anyhow::Result<T>
where
    T: Send + 'static,
    F: FnOnce() -> anyhow::Result<T> + Send + 'static,
{
    io.spawn_blocking(work)
        .await
        .map_err(|error| anyhow::anyhow!("the blocking task did not finish: {error}"))?
}

/// Unix seconds now; the one clock the state layer stamps with.
pub(crate) fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or_default()
}
