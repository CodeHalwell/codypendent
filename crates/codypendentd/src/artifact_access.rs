use codypendent_daemon::artifacts::ArtifactStore;
use codypendent_protocol::{RunId, SessionId};
use codypendent_runtime::agent::FrameworkAgentRuntime;
use sqlx::SqlitePool;

pub(crate) fn attach(
    runtime: FrameworkAgentRuntime,
    pool: &SqlitePool,
    store: ArtifactStore,
    session: SessionId,
    run: RunId,
) -> FrameworkAgentRuntime {
    #[cfg(unix)]
    {
        runtime.with_artifact_reader(crate::scoped_artifact_reader::scoped_artifact_reader(
            pool, store, session, run,
        ))
    }
    #[cfg(not(unix))]
    {
        let _ = (pool, store, session, run);
        runtime
    }
}
