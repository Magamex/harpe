//! Honest per-panel resource accounting.
//!
//! The daemon samples the process tree rooted at each PTY child once a second.
//! Children are included because MCP servers and helpers are a common source
//! of the memory growth users blame on the terminal. Nothing leaves the
//! machine and no prompt text is read.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System};
use tokio::sync::broadcast::{self, error::RecvError};

use crate::session::SessionManager;

/// Sampling is cheap enough for a single daemon but far too expensive to run
/// on every `session.list` request.
pub const SAMPLE_INTERVAL: Duration = Duration::from_secs(1);

/// Resource snapshot exposed in `session.list`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ResourceUsage {
    /// Resident memory of the PTY child and all its descendants, in bytes.
    pub memory_bytes: u64,
    /// Sum of CPU percentages across the tree. It can exceed 100% on multicore
    /// systems; that is intentional and comparable across panels.
    pub cpu_percent: f32,
    /// Descendant processes, excluding the PTY child itself.
    pub children: usize,
}

/// A process reduced to the fields needed for aggregation. Keeping this type
/// separate from `sysinfo::Process` makes the tree rules testable.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProcessSample {
    pub pid: u32,
    pub parent: Option<u32>,
    pub memory_bytes: u64,
    pub cpu_percent: f32,
}

/// Aggregates a root process and every reachable descendant.
///
/// A visited set prevents cycles and shared ancestors from being counted
/// twice. Missing processes are skipped so a child exiting mid-sample does not
/// erase the rest of the tree.
pub fn aggregate_samples(samples: &[ProcessSample], root: u32) -> ResourceUsage {
    let mut present = HashSet::new();
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for sample in samples {
        present.insert(sample.pid);
        if let Some(parent) = sample.parent {
            children.entry(parent).or_default().push(sample.pid);
        }
    }
    if !present.contains(&root) {
        return ResourceUsage::default();
    }

    let mut usage = ResourceUsage::default();
    let mut visited = HashSet::new();
    let mut stack = vec![root];
    while let Some(pid) = stack.pop() {
        if !visited.insert(pid) {
            continue;
        }
        let Some(sample) = samples.iter().find(|sample| sample.pid == pid) else {
            continue;
        };
        usage.memory_bytes = usage.memory_bytes.saturating_add(sample.memory_bytes);
        if sample.cpu_percent.is_finite() {
            usage.cpu_percent += sample.cpu_percent;
        }
        if let Some(kids) = children.get(&pid) {
            stack.extend(kids.iter().copied());
        }
    }
    usage.children = visited.len().saturating_sub(1);
    usage
}

/// Aggregates one session from samples already collected for the whole system.
pub fn sample_tree(samples: &[ProcessSample], root: Option<u32>) -> ResourceUsage {
    match root {
        Some(pid) => aggregate_samples(samples, pid),
        None => ResourceUsage::default(),
    }
}

/// Reads a minimal process snapshot from the OS.
pub fn collect_samples(system: &System) -> Vec<ProcessSample> {
    system
        .processes()
        .iter()
        .map(|(pid, process)| ProcessSample {
            pid: pid.as_u32(),
            parent: process.parent().map(|parent| parent.as_u32()),
            memory_bytes: process.memory(),
            cpu_percent: process.cpu_usage(),
        })
        .collect()
}

fn process_fields() -> ProcessRefreshKind {
    // Parent, memory and CPU are all we need. Skipping disks, exe paths and
    // tasks keeps a one-second sample cheap on large machines.
    ProcessRefreshKind::nothing().with_memory().with_cpu()
}

fn new_system() -> Result<System> {
    System::new_with_specifics(RefreshKind::nothing().with_processes(process_fields()))
        .map_err(|error| anyhow::anyhow!("init process sampler: {error}"))
}

fn refresh(system: &mut System) {
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, process_fields());
}

/// Spawns the daemon's sampler. The first refresh establishes the CPU baseline;
/// the first useful value arrives on the next tick, as `sysinfo` requires.
pub fn spawn_sampler(
    manager: SessionManager,
    mut shutdown: broadcast::Receiver<()>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let Ok(mut system) = new_system() else {
            return;
        };
        refresh(&mut system);

        let mut ticker = tokio::time::interval(SAMPLE_INTERVAL);
        // The immediate tick would produce zero CPU; consume it before
        // entering the select loop so the next one is one interval later.
        ticker.tick().await;

        loop {
            tokio::select! {
                signal = shutdown.recv() => match signal {
                    Ok(()) | Err(RecvError::Closed) => break,
                    Err(RecvError::Lagged(_)) => continue,
                },
                _ = ticker.tick() => {
                    refresh(&mut system);
                    let samples = collect_samples(&system);
                    for info in manager.list() {
                        let usage = sample_tree(&samples, info.pid);
                        if let Some(session) = manager.get(&info.id) {
                            session.set_usage(usage);
                        }
                    }
                }
            }
        }
    })
}
