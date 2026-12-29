//! Codex starts some stdio tools and session hooks as separate group leaders.
//! Remember them while the private ACP process group is still anchored by
//! its unreaped child. Never infer ownership from a path or command alone.
use std::collections::HashMap;
use std::io;
use std::time::Duration;

use libproc::bsd_info::BSDInfo;
use libproc::proc_pid::{pidinfo, pidpath};
use libproc::processes::{pids_by_type, ProcFilter};
use rustix::process::{kill_process, Pid, Signal};
use tokio::time::Instant;

const HOOK_GRACE: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
struct Identity {
    pid: u32,
    uid: u32,
    start: (u64, u64),
}

fn info(pid: u32) -> Option<BSDInfo> {
    let row = pidinfo::<BSDInfo>(i32::try_from(pid).ok()?, 0).ok()?;
    // A zombie is already dead. Never signal one or wait for launchd to reap it.
    (row.pbi_pid == pid && row.pbi_status != 5).then_some(row)
}

impl Identity {
    fn of(row: &BSDInfo) -> Self {
        Self {
            pid: row.pbi_pid,
            uid: row.pbi_uid,
            start: (row.pbi_start_tvsec, row.pbi_start_tvusec),
        }
    }

    fn current(self, group: u32) -> Option<BSDInfo> {
        info(self.pid).filter(|row| Self::of(row) == self && row.pbi_pgid == group)
    }
}

fn group(pgrpid: u32) -> impl Iterator<Item = BSDInfo> {
    pids_by_type(ProcFilter::ByProgramGroup { pgrpid })
        .unwrap_or_default()
        .into_iter()
        .filter_map(info)
        .filter(move |row| row.pbi_pgid == pgrpid)
}

pub(super) struct Helpers {
    adapter: u32,
    leaders: HashMap<Identity, Instant>,
}

impl Helpers {
    pub(super) fn new(adapter: u32) -> Self {
        Self {
            adapter,
            leaders: HashMap::new(),
        }
    }

    pub(super) fn sample(&mut self) {
        self.leaders.retain(|key, _| key.current(key.pid).is_some());
        for server in group(self.adapter) {
            let owner = Identity::of(&server);
            let Ok(path) = pidpath(owner.pid as i32) else {
                continue;
            };
            if std::path::Path::new(&path)
                .file_name()
                .is_none_or(|n| n != "codex")
            {
                continue;
            }
            let children =
                pids_by_type(ProcFilter::ByParentProcess { ppid: owner.pid }).unwrap_or_default();
            for child in children.into_iter().filter_map(info) {
                if child.pbi_ppid == owner.pid
                    && child.pbi_pgid == child.pbi_pid
                    && child.pbi_uid == owner.uid
                    && owner.current(self.adapter).is_some()
                {
                    self.leaders
                        .entry(Identity::of(&child))
                        .or_insert_with(Instant::now);
                }
            }
        }
    }

    pub(super) async fn finish(mut self) -> io::Result<()> {
        let start = Instant::now();
        let mut pending = HashMap::new();
        loop {
            let now = Instant::now();
            self.leaders.retain(|leader, first| {
                let Some(row) = leader.current(leader.pid) else {
                    return false;
                };
                // Let hooks complete within their own window. Also allow a
                // short drain for long-running servers that just lost stdin.
                if now - *first < HOOK_GRACE || now - start < Duration::from_millis(750) {
                    return true;
                }
                if row.pbi_ppid != 1 {
                    return false;
                }
                let members: Vec<_> = group(leader.pid)
                    .filter(|m| m.pbi_uid == leader.uid)
                    .map(|m| Identity::of(&m))
                    .collect();
                // Recheck after enumeration. Only signal individual verified
                // members, never a global process name or a stale group ID.
                if leader.current(leader.pid).is_some_and(|m| m.pbi_ppid == 1) {
                    pending.insert(*leader, leader.pid);
                    for member in members {
                        pending.insert(member, leader.pid);
                    }
                }
                false
            });
            if self.leaders.is_empty() {
                break;
            }
            tokio::time::sleep(POLL).await;
        }
        for signal in [Signal::TERM, Signal::KILL] {
            if pending.is_empty() {
                return Ok(());
            }
            tracing::info!(
                count = pending.len(),
                ?signal,
                "Stopping detached ACP helpers"
            );
            for (&member, &pgid) in &pending {
                if member.current(pgid).is_some() {
                    if let Some(pid) = Pid::from_raw(member.pid as i32) {
                        let _ = kill_process(pid, signal);
                    }
                }
            }
            for _ in 0..5 {
                tokio::time::sleep(POLL).await;
                pending.retain(|member, pgid| member.current(*pgid).is_some());
                if pending.is_empty() {
                    return Ok(());
                }
            }
        }
        Err(io::Error::other("detached ACP helpers did not exit"))
    }
}
