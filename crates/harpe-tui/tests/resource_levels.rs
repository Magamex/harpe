//! Contracts for the resource threshold used to colour memory and CPU.
//!
//! The thresholds are view decisions over the sample the daemon already
//! publishes: no process is sampled, no session is touched and nothing is
//! written.

use harpe_server::resources::ResourceUsage;
use harpe_tui::agents::{
    resource_color, resource_level, ResourceLevel, CPU_HIGH_PERCENT, CPU_WARN_PERCENT,
    MEMORY_HIGH_BYTES, MEMORY_WARN_BYTES,
};
use ratatui::style::Color;

fn usage(memory_bytes: u64, cpu_percent: f32, children: usize) -> ResourceUsage {
    ResourceUsage {
        memory_bytes,
        cpu_percent,
        children,
    }
}

#[test]
fn memory_warns_at_half_a_gib_and_flags_a_full_gib() {
    assert_eq!(
        resource_level(&usage(MEMORY_WARN_BYTES - 1, 0.0, 0)),
        ResourceLevel::Normal
    );
    assert_eq!(
        resource_level(&usage(MEMORY_WARN_BYTES, 0.0, 0)),
        ResourceLevel::Warn
    );
    assert_eq!(
        resource_level(&usage(MEMORY_HIGH_BYTES - 1, 0.0, 0)),
        ResourceLevel::Warn
    );
    assert_eq!(
        resource_level(&usage(MEMORY_HIGH_BYTES, 0.0, 0)),
        ResourceLevel::High
    );
}

#[test]
fn cpu_warns_at_half_and_flags_ninety_percent() {
    assert_eq!(
        resource_level(&usage(0, CPU_WARN_PERCENT - 0.1, 0)),
        ResourceLevel::Normal
    );
    assert_eq!(
        resource_level(&usage(0, CPU_WARN_PERCENT, 0)),
        ResourceLevel::Warn
    );
    assert_eq!(
        resource_level(&usage(0, CPU_HIGH_PERCENT - 0.1, 0)),
        ResourceLevel::Warn
    );
    assert_eq!(
        resource_level(&usage(0, CPU_HIGH_PERCENT, 0)),
        ResourceLevel::High
    );
    // Multicore sums can exceed 100%; they stay in the high band.
    assert_eq!(resource_level(&usage(0, 240.0, 0)), ResourceLevel::High);
}

#[test]
fn the_worst_metric_wins_and_children_never_colour_the_row() {
    let memory_warn = usage(MEMORY_WARN_BYTES, 0.0, 0);
    let cpu_high = usage(0, CPU_HIGH_PERCENT, 0);
    assert_eq!(
        resource_level(&usage(MEMORY_WARN_BYTES, CPU_HIGH_PERCENT, 0)),
        ResourceLevel::High
    );
    assert_eq!(resource_level(&memory_warn), ResourceLevel::Warn);
    assert_eq!(resource_level(&cpu_high), ResourceLevel::High);
    assert_eq!(
        resource_level(&usage(0, 0.0, 99)),
        ResourceLevel::Normal,
        "descendant count alone is not a consumption signal"
    );
}

#[test]
fn non_finite_cpu_is_read_as_zero() {
    assert_eq!(
        resource_level(&usage(0, f32::NAN, 2)),
        ResourceLevel::Normal
    );
    assert_eq!(
        resource_level(&usage(0, f32::INFINITY, 2)),
        ResourceLevel::Normal
    );
    assert_eq!(
        resource_level(&usage(0, f32::NEG_INFINITY, 2)),
        ResourceLevel::Normal
    );
}

#[test]
fn normal_rows_stay_uncoloured_and_high_rows_are_red() {
    assert_eq!(resource_color(ResourceLevel::Normal), None);
    assert_eq!(resource_color(ResourceLevel::Warn), Some(Color::Yellow));
    assert_eq!(resource_color(ResourceLevel::High), Some(Color::Red));
}
