//! Contracts for the per-panel resource accounting.
//!
//! The sampler talks to the OS, but the aggregation that decides what belongs
//! to a session is pure and tested here with synthetic process trees.

use harpe_server::resources::{aggregate_samples, ProcessSample, ResourceUsage};

fn sample(pid: u32, parent: Option<u32>, memory: u64, cpu: f32) -> ProcessSample {
    ProcessSample {
        pid,
        parent,
        memory_bytes: memory,
        cpu_percent: cpu,
    }
}

#[test]
fn aggregate_includes_the_tree_and_ignores_unrelated_processes() {
    let samples = vec![
        sample(10, Some(1), 100, 1.0),
        sample(11, Some(10), 20, 2.5),
        sample(12, Some(11), 30, 0.5),
        sample(13, Some(10), 40, 1.0),
        sample(99, Some(1), 999, 99.0),
    ];

    assert_eq!(
        aggregate_samples(&samples, 10),
        ResourceUsage {
            memory_bytes: 190,
            cpu_percent: 5.0,
            children: 3,
        }
    );
}

#[test]
fn aggregate_missing_root_is_empty() {
    let samples = vec![sample(11, Some(10), 20, 2.0)];
    assert_eq!(aggregate_samples(&samples, 10), ResourceUsage::default());
}

#[test]
fn aggregate_does_not_double_count_a_cycle() {
    let samples = vec![
        sample(10, Some(11), 100, 1.0),
        sample(11, Some(10), 50, 2.0),
    ];

    assert_eq!(
        aggregate_samples(&samples, 10),
        ResourceUsage {
            memory_bytes: 150,
            cpu_percent: 3.0,
            children: 1,
        }
    );
}

#[test]
fn aggregate_saturates_memory_instead_of_overflowing() {
    let samples = vec![
        sample(10, None, u64::MAX - 5, 0.0),
        sample(11, Some(10), 10, 0.0),
    ];

    assert_eq!(aggregate_samples(&samples, 10).memory_bytes, u64::MAX);
}

#[test]
fn older_clients_can_read_a_snapshot_without_resources() {
    let info: harpe_server::session::SessionInfo = serde_json::from_value(serde_json::json!({
        "id": "s1",
        "command": ["opencode"],
        "alive": true,
        "cols": 80,
        "rows": 24,
        "state": "Unknown",
        "needs_decision": false,
        "lines": 0,
        "bytes": 0,
        "limit_lines": 10_000,
    }))
    .unwrap();

    assert_eq!(info.pid, None);
    assert_eq!(info.usage, ResourceUsage::default());
}
