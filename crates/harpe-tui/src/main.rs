//! Minimal CLI for the viewer, offline replay and the local control daemon.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand};
use harpe_delegate::{
    apply as apply_delegation, candidate_paths as delegation_candidate_paths,
    list as delegation_list, plan as plan_delegation, prune as prune_delegation,
    reasons as delegation_reasons, record as record_delegation, remove as remove_delegation,
    trace as delegation_trace, value as delegation_value, Request as DelegateRequest,
    Verdict as DelegationVerdict,
};
use harpe_instructions::{
    apply_block, digest, render_block, resolve_target, AddRequest as InstructionRequest,
    InstructionStore,
};
use harpe_memory::{AddRequest, MemoryStore};
use harpe_profile::{panel_path, CostReport, PanelMode, Profile, ProfileConfig};
use harpe_receipts::{ChecksConfig, ReceiptStore};
use harpe_review::rdd;
use harpe_review::ReviewConfig;
use harpe_server::{client, daemon, protocol};
use harpe_skills::{
    apply_skill, builtin_markdown, builtin_matches, builtin_skill, parse_skill, registry,
    render_skill, resolve_root, select as select_skills, AddRequest as SkillRequest, SkillStore,
    BUILTIN_ID,
};
use harpe_tasks::{Risk, TaskRequest, TaskStore, Understanding};
use harpe_workflow::{handoff as workflow_handoff, Config as WorkflowConfig, NEXT_SCHEMA};

use harpe_tui::annotations::{
    observe as observe_annotations, AnnotationSeverity, AnnotationStatus,
};
use harpe_tui::compose::{compose as compose_prompt, delegation_summary};
use harpe_tui::help::{keys_text, KeyView};
use harpe_tui::layout::LayoutMode;
use harpe_tui::memory::with_memory;
use harpe_tui::mux::Prefix;
use harpe_tui::mux_run::{resolve_tabs, run_mux};
use harpe_tui::notify::Mode as NotifyMode;
use harpe_tui::panel_trust::parse_token_bindings;
use harpe_tui::review::{observe as observe_review, ReviewStatus};
use harpe_tui::run::{run, run_agents, run_replay, ViewOptions};
use harpe_tui::trace::{observe as observe_trace, TraceStatus};
use harpe_tui::workflow::{observe_for, observe_rdd};

#[derive(Parser, Debug)]
#[command(
    name = "harpe",
    version,
    about = "Harpe terminal viewer and control CLI"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Launch a command and attach the viewer: harpe view -- cmd.exe /c echo HI
    View {
        #[arg(last = true, required = true)]
        command: Vec<String>,
        #[arg(long)]
        record: Option<PathBuf>,
        #[arg(long)]
        stats: Option<PathBuf>,
        #[arg(long, default_value_t = 60)]
        fps: u16,
        #[arg(long, default_value_t = 10_000)]
        scrollback: usize,
    },
    /// Replay a recording without a real terminal.
    Replay {
        input: PathBuf,
        #[arg(long)]
        out: Option<PathBuf>,
        #[arg(long)]
        stats: Option<PathBuf>,
    },
    /// Live agent sidebar with states, notices and bounded resources.
    Agents {
        #[arg(long, default_value = protocol::DEFAULT_PIPE)]
        pipe: String,
        #[arg(long, default_value_t = 250)]
        interval_ms: u64,
        /// Root with `tasks/` and `receipts/`; no global config is written.
        #[arg(long, default_value = ".harpe")]
        workflow_dir: PathBuf,
        /// Repository root used to discover review candidates; read-only.
        #[arg(long, default_value = ".")]
        repo: PathBuf,
    },
    /// Local web shell: dashboard, diff/routing and an optional PTY terminal.
    /// `/terminal` and `/workspace` allow 8 WebSockets total and 2 per session.
    Serve {
        #[arg(long, default_value = protocol::DEFAULT_PIPE)]
        pipe: String,
        /// Root with `profile.json`, `tasks/`, `receipts/` and the layout.
        #[arg(long, default_value = ".harpe")]
        dir: PathBuf,
        /// 0 picks an ephemeral port; the real URL is printed.
        #[arg(long, default_value_t = 0)]
        port: u16,
        /// Fixed token for tests/scripts; a UUID v4 is generated otherwise.
        #[arg(long)]
        token: Option<String>,
        /// Open the page in the default browser; off by default.
        #[arg(long)]
        open: bool,
        /// Allow keystrokes to reach the PTY; off by default.
        #[arg(long)]
        allow_input: bool,
        /// Allow the browser to resize the PTY; off by default.
        #[arg(long)]
        allow_resize: bool,
        /// Allow `/config` and the review doors to write configuration, freezes and acks under `.harpe/`; off by default.
        #[arg(long)]
        allow_write: bool,
        /// Allow `/config` and `/home` to start and close sessions and bots; off by default.
        #[arg(long)]
        allow_start: bool,
        /// Allow `/api/github` to read the open pull request and its checks; off by default.
        #[arg(long)]
        allow_github: bool,
        /// <id|id8|label>=<token>, repeatable; resolved on each attach.
        #[arg(long = "panel-token")]
        panel_tokens: Vec<String>,
        /// Project root to expose in `/projects`; repeatable.
        #[arg(long)]
        project: Vec<PathBuf>,
    },
    /// Full-screen multiplexor: one pane per session, prefix-key control.
    Mux {
        #[arg(long, default_value = protocol::DEFAULT_PIPE)]
        pipe: String,
        #[arg(long, default_value_t = 60)]
        fps: u16,
        #[arg(long, default_value = "ctrl-b")]
        prefix: String,
        #[arg(long, default_value = "even-horizontal")]
        layout: String,
        /// Tab group: [workspace/][name:]id1,id2. Repeat for more tabs.
        #[arg(long = "tab")]
        tabs: Vec<String>,
        /// Scoped token for a delegated panel: ID=TOKEN. Repeatable; tokens
        /// stay in memory and never appear in session.list. Put it before any
        /// trailing session ids.
        #[arg(long = "token", value_name = "ID=TOKEN")]
        tokens: Vec<String>,
        /// Tmux-pure mode: no agent states or notices, just panes and resources.
        #[arg(long)]
        plain: bool,
        /// Force native OSC 9 notifications for blocked agents.
        #[arg(long, conflicts_with = "no_notify")]
        notify: bool,
        /// Disable native OSC 9 notifications.
        #[arg(long)]
        no_notify: bool,
        /// Which severities the `a:<n>` title marker counts. `high` counts
        /// only alto and medio findings; it never changes files or profiles.
        #[arg(long, value_enum, default_value_t = AnnotationSeverity::All)]
        severity: AnnotationSeverity,
        /// Root with `profile.json`; no global config is written.
        #[arg(long, default_value = ".harpe")]
        profile_dir: PathBuf,
        /// Opt in to memory injection for sessions created from the picker.
        #[arg(long)]
        memory_dir: Option<PathBuf>,
        /// Restore the saved layout from `profile_dir` instead of --tab/ids.
        /// Read-only: dead sessions are dropped, none are created.
        #[arg(long)]
        restore_layout: bool,
        /// Session ids; when omitted, every live session is attached.
        #[arg(trailing_var_arg = true)]
        ids: Vec<String>,
    },
    /// Project memory stored as plain Markdown files in the repo.
    Memory {
        /// Directory holding the entries; no global config is written.
        #[arg(long, default_value = ".harpe/memory")]
        dir: PathBuf,
        #[command(subcommand)]
        command: MemoryCommand,
    },
    /// Saved commands: hand-editable JSON; the CLI is the only writer.
    Commands {
        /// Directory holding `commands.json`.
        #[arg(long, default_value = ".harpe")]
        dir: PathBuf,
        /// Repository root used as the write boundary.
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        #[command(subcommand)]
        command: CommandCommand,
    },
    /// Proportional tasks stored as plain Markdown files in the repo.
    Tasks {
        /// Directory holding the task documents; no global config is written.
        #[arg(long, default_value = ".harpe/tasks")]
        dir: PathBuf,
        #[command(subcommand)]
        command: TaskCommand,
    },
    /// Verifiable receipts for automatic checks, stored as plain JSON.
    Receipts {
        /// Directory holding the receipts; no global config is written.
        #[arg(long, default_value = ".harpe/receipts")]
        dir: PathBuf,
        #[command(subcommand)]
        command: ReceiptCommand,
    },
    /// Deterministic review depth from hand-editable rules; no model is called.
    Review {
        /// Root with `review.json`; no global config is written.
        #[arg(long, default_value = ".harpe")]
        dir: PathBuf,
        #[command(subcommand)]
        command: ReviewCommand,
    },
    /// Delegation with a nameable motive: plan and apply an isolated worktree.
    Delegate {
        /// Repository root used to freeze the candidate and own the worktree.
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Root with `tasks/` and `review.json`; no global config is written.
        #[arg(long, default_value = ".harpe")]
        dir: PathBuf,
        #[command(subcommand)]
        command: DelegateCommand,
    },
    /// Hand-editable instruction library and a delimited block for the agent.
    Instructions {
        /// Directory holding the Markdown entries; no global config is written.
        #[arg(long, default_value = ".harpe/instructions")]
        dir: PathBuf,
        #[command(subcommand)]
        command: InstructionCommand,
    },
    /// Hand-editable skill library with a verified, on-demand convention.
    Skills {
        /// Directory holding the Markdown entries; no global config is written.
        #[arg(long, default_value = ".harpe/skills")]
        dir: PathBuf,
        #[command(subcommand)]
        command: SkillCommand,
    },
    /// Guardrail diagnosis, the deny-list and approved undo of own writes.
    Guard {
        /// Repository root used as the boundary; defaults to the working dir.
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        #[command(subcommand)]
        command: GuardCommand,
    },
    /// Read-only report of CLI, daemon and saved-file compatibility.
    Compat {
        /// Control pipe of the daemon to query; never written.
        #[arg(long, default_value = protocol::DEFAULT_PIPE)]
        pipe: String,
        /// Profile directory with the saved layout and ratios.
        #[arg(long, default_value = ".harpe")]
        dir: PathBuf,
        /// One line per item instead of JSON.
        #[arg(long)]
        text: bool,
    },
    /// Deterministic workflow state derived from files (read-only).
    Workflow {
        /// Root with `tasks/` and `receipts/`; no global config is written.
        #[arg(long, default_value = ".harpe")]
        dir: PathBuf,
        #[command(subcommand)]
        command: WorkflowCommand,
    },
    /// Headless Edge/Chrome checks with CDP; evidence stays under `.harpe`.
    Browser {
        #[command(subcommand)]
        command: BrowserCommand,
    },
    /// Project flow profile, per-panel bypass and a read-only cost counter.
    Profile {
        /// Root with `profile.json`; no global config is written.
        #[arg(long, default_value = ".harpe")]
        dir: PathBuf,
        #[command(subcommand)]
        command: ProfileCommand,
    },
    /// Print the fixed shortcut tables without starting a TUI or daemon.
    Keys {
        #[arg(long, value_enum, default_value_t = KeysView::All)]
        view: KeysView,
        #[arg(long, default_value = "Ctrl+B")]
        prefix: String,
    },
    /// Comprueba si hay una versión nueva; sólo lectura.
    Update {
        /// Consulta los tags del repo público; no descarga ni escribe nada.
        #[arg(long)]
        check: bool,
        /// Reporte `harpe-update-check/v1` en JSON.
        #[arg(long)]
        json: bool,
    },
    /// Detecta runtimes de modelos locales en loopback; sólo lectura.
    Providers {
        #[command(subcommand)]
        command: ProvidersCommand,
    },
    /// Control the persistent session daemon.
    Server {
        #[command(subcommand)]
        command: ServerCommand,
    },
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum KeysView {
    Mux,
    Agents,
    #[value(alias = "visor")]
    Viewer,
    All,
}

#[derive(Subcommand, Debug)]
enum MemoryCommand {
    /// Create the memory directory and an empty `.gitkeep`.
    Init,
    /// Add a decision, convention or learning as one Markdown file.
    Add {
        #[arg(long)]
        title: String,
        #[arg(long, default_value = "note")]
        kind: String,
        /// Why the entry exists; required by the file format.
        #[arg(long)]
        why: String,
        #[arg(long = "tag")]
        tags: Vec<String>,
        #[arg(long)]
        body: Option<String>,
        /// Read the Markdown body from a file instead of `--body`.
        #[arg(long = "body-file")]
        body_file: Option<PathBuf>,
    },
    /// Search entries by substring; output is JSON.
    Search {
        query: String,
        #[arg(long)]
        tag: Option<String>,
        #[arg(long, default_value_t = 10)]
        limit: usize,
    },
    /// Print one entry as stored Markdown.
    Show { id: String },
    /// Print a bounded digest suitable for an agent's context.
    Context {
        #[arg(long, default_value_t = 10)]
        limit: usize,
        #[arg(long, default_value_t = 2_000)]
        max_chars: usize,
    },
}

#[derive(Subcommand, Debug)]
enum CommandCommand {
    /// List commands without the command text; `--json` includes it.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Show one command.
    Show {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Add a command; `--var name` is required, `--var name=default` is not.
    Add {
        #[arg(long)]
        id: String,
        #[arg(long)]
        name: String,
        #[arg(long)]
        command: String,
        #[arg(long)]
        description: Option<String>,
        #[arg(long = "var")]
        vars: Vec<String>,
    },
    /// Remove one command by id.
    Remove { id: String },
}

#[derive(Subcommand, Debug)]
enum TaskCommand {
    /// Create the task directory and an empty `.gitkeep`.
    Init,
    /// Classify a task and write a document only when it is large.
    Plan {
        #[arg(long)]
        title: String,
        /// `clear` or `unclear`; unclear forces a document.
        #[arg(long, default_value = "clear")]
        understanding: String,
        /// `low`, `medium` or `high`; medium and high force a document.
        #[arg(long, default_value = "low")]
        risk: String,
        /// Whether the task can be resumed from the diff.
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
        resumable: bool,
        #[arg(long)]
        spec: Option<String>,
        /// Read the specification from a file instead of `--spec`.
        #[arg(long = "spec-file")]
        spec_file: Option<PathBuf>,
    },
    /// List large-task documents as JSON.
    List,
    /// Print one task document as stored Markdown.
    Show { id: String },
    /// Append optional lines to `## Avance` and `## Pendiente`.
    Update {
        id: String,
        #[arg(long)]
        advance: Option<String>,
        #[arg(long)]
        pending: Option<String>,
    },
    /// Print the handoff prompt that points to one task document.
    Prompt { id: String },
}

#[derive(Subcommand, Debug)]
enum ReceiptCommand {
    /// Freeze the candidate, run the configured checks and write a receipt.
    Check {
        /// Repository root; defaults to the current directory.
        #[arg(long)]
        repo: Option<PathBuf>,
        /// Config file; defaults to <repo>/.harpe/checks.json.
        #[arg(long)]
        config: Option<PathBuf>,
        /// Extra files to freeze (for example untracked ones).
        #[arg(long = "path")]
        paths: Vec<String>,
    },
    /// List receipts as JSON.
    List,
    /// Print one receipt as stored JSON.
    Show { id: String },
}

#[derive(Subcommand, Debug)]
enum ReviewCommand {
    /// Print the effective rules as JSON; reads nothing else.
    Rules,
    /// Classify the candidate without running checks or writing files.
    Classify {
        /// Repository root; defaults to the current directory.
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Extra candidate files, relative to --repo.
        #[arg(long = "path")]
        paths: Vec<String>,
        /// Explicit rules file; defaults to <dir>/review.json.
        #[arg(long)]
        config: Option<PathBuf>,
    },
    /// Print the review plan (level, lenses and check names) as JSON.
    Plan {
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        #[arg(long = "path")]
        paths: Vec<String>,
        #[arg(long)]
        config: Option<PathBuf>,
        /// Checks file; defaults to <repo>/.harpe/checks.json.
        #[arg(long)]
        checks: Option<PathBuf>,
    },
    /// Freeze the current candidate and plan; writes only with --approve.
    Freeze {
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        #[arg(long = "path")]
        paths: Vec<String>,
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        checks: Option<PathBuf>,
        /// Explicit confirmation; without it nothing is written.
        #[arg(long)]
        approve: bool,
    },
    /// Acknowledge a frozen candidate after a human review; --approve writes.
    Ack {
        #[arg(long)]
        candidate: String,
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        #[arg(long = "path")]
        paths: Vec<String>,
        #[arg(long)]
        config: Option<PathBuf>,
        /// Counts as `count,high,medium,low`; omitted means all zero.
        #[arg(long)]
        findings: Option<String>,
        /// Bounded human note (≤200 chars); never stored in full findings.
        #[arg(long)]
        note: Option<String>,
        #[arg(long)]
        approve: bool,
    },
    /// Print the bounded prompt for the next review step as plain text.
    Prompt {
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        #[arg(long = "path")]
        paths: Vec<String>,
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        checks: Option<PathBuf>,
    },
    /// Turn reviewer findings about a frozen candidate into a bounded handoff.
    Annotate {
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        #[arg(long = "path")]
        paths: Vec<String>,
        #[arg(long)]
        config: Option<PathBuf>,
        #[arg(long)]
        checks: Option<PathBuf>,
        /// SHA-256 frozen by `harpe review classify`.
        #[arg(long)]
        candidate: String,
        /// JSON file with the declared findings.
        #[arg(long)]
        findings: PathBuf,
        /// Task id whose document the handoff points at, if any.
        #[arg(long)]
        task: Option<String>,
        /// Print only the handoff text, suitable for `--prompt`.
        #[arg(long)]
        text: bool,
    },
}

/// Shared inputs for every delegation subcommand that needs a plan.
#[derive(Args, Debug)]
struct DelegateOptions {
    /// Task id in `<dir>/tasks`; handoffs point at its file.
    #[arg(long)]
    task: Option<String>,
    /// Explicit motive: `explorar`, `paralelo` or `verificar`.
    #[arg(long)]
    reason: Option<String>,
    /// Destination of the isolated worktree; outside the repo by default.
    #[arg(long)]
    worktree: Option<PathBuf>,
    /// Allow a worktree inside the repo, with the confusion warning.
    #[arg(long)]
    allow_inside: bool,
    /// Current delegation depth; two levels is the hard limit.
    #[arg(long, default_value_t = 0)]
    depth: usize,
    /// Panels already used by this task; two per task is the hard limit.
    #[arg(long, default_value_t = 0)]
    panels: usize,
    /// Extra candidate files, relative to `--repo`.
    #[arg(long = "path")]
    paths: Vec<String>,
    /// Keep the old empty candidate (clean HEAD) instead of the real diff;
    /// cannot be combined with `--path`.
    #[arg(long, conflicts_with = "paths")]
    no_candidate: bool,
}

#[derive(Subcommand, Debug)]
enum DelegateCommand {
    /// Print the three declared motives as JSON; reads nothing else.
    Reasons,
    /// Print a bounded, read-only delegation plan as JSON.
    Plan(DelegateOptions),
    /// Print the bounded handoff prompt; no worktree is created.
    Prompt(DelegateOptions),
    /// Check the target and limits without writing anything.
    Check(DelegateOptions),
    /// Create the worktree and prompt after explicit approval.
    Apply {
        #[command(flatten)]
        options: DelegateOptions,
        /// Explicit confirmation; without it nothing is written.
        #[arg(long)]
        approve: bool,
    },
    /// Remove a managed worktree after explicit approval.
    Remove {
        /// Worktree to remove; must be a git worktree of `--repo`.
        #[arg(long)]
        worktree: PathBuf,
        /// Explicit confirmation for a destructive action.
        #[arg(long)]
        approve: bool,
    },
    /// List, and optionally prune, git worktree entries whose directory is gone.
    Prune {
        /// Execute `git worktree prune`; without it this is a dry-run.
        #[arg(long)]
        approve: bool,
        /// Also accept prunable entries that are not in the delegation audit.
        #[arg(long)]
        include_unknown: bool,
        /// Print a readable block instead of the JSON report.
        #[arg(long)]
        text: bool,
    },
    /// Append a human verdict about one delegation; never inferred by a model.
    Outcome {
        /// Worktree whose delegation is being evaluated.
        #[arg(long)]
        worktree: PathBuf,
        /// Frozen candidate, needed only if the worktree has more than one.
        #[arg(long)]
        candidate: Option<String>,
        /// `valio`, `no_valio` or `incierto` (accents accepted).
        #[arg(long)]
        verdict: String,
        /// Bounded explanation; secrets are rejected.
        #[arg(long)]
        note: String,
    },
    /// Print a read-only report of delegation value and bounded cost.
    Value,
    /// Rebuild the local audit as a bounded timeline; prints no notes or tokens.
    Trace {
        /// Show only one worktree (path matching ignores case and separator).
        #[arg(long)]
        worktree: Option<PathBuf>,
        /// Show only candidates whose frozen hash starts with this prefix.
        #[arg(long)]
        candidate: Option<String>,
        /// Print only the paste-ready block, without the JSON wrapper.
        #[arg(long)]
        text: bool,
    },
    /// List every recorded delegation as a read-only inventory.
    List {
        /// Print one readable line per delegation instead of the JSON inventory.
        #[arg(long)]
        text: bool,
    },
}

#[derive(Subcommand, Debug)]
enum InstructionCommand {
    /// Create the instruction directory and an empty `.gitkeep`.
    Init,
    /// Add one Markdown entry with a motive and its loading contexts.
    Add {
        #[arg(long)]
        title: String,
        #[arg(long)]
        why: String,
        /// `general` always loads; any other name is a context.
        #[arg(long = "context")]
        contexts: Vec<String>,
        #[arg(long)]
        body: String,
    },
    /// List entries as JSON.
    List,
    /// Print one entry as stored Markdown.
    Show { id: String },
    /// Print the bounded, delimited block (no file is written).
    Render {
        #[arg(long, default_value = "general")]
        context: String,
    },
    /// Install the block in an agent's instruction file. Dry run by default.
    Install {
        #[arg(long, default_value = "general")]
        context: String,
        /// `opencode` has a verified default: AGENTS.md in the working dir.
        #[arg(long, default_value = "opencode")]
        agent: String,
        /// Explicit destination; required for agents without a verified convention.
        #[arg(long)]
        file: Option<PathBuf>,
        /// Actually write; without it the resulting file is only printed.
        #[arg(long)]
        apply: bool,
        /// Replace a block edited by hand (foreign blocks are never touched).
        #[arg(long)]
        force: bool,
        /// Acknowledge a deliberate destination outside the repository.
        #[arg(long)]
        allow_outside: bool,
    },
}

#[derive(Subcommand, Debug)]
enum SkillCommand {
    /// Create the skill directory and an empty `.gitkeep`.
    Init,
    /// Add one Markdown entry with a description, motive and contexts.
    Add {
        #[arg(long)]
        title: String,
        #[arg(long)]
        description: String,
        #[arg(long)]
        why: String,
        /// `general` always loads; any other name is a context.
        #[arg(long = "context")]
        contexts: Vec<String>,
        #[arg(long)]
        body: String,
    },
    /// List entries as JSON.
    List,
    /// Print one entry as stored Markdown.
    Show { id: String },
    /// Print the SKILL.md an agent would load; no file is written.
    Render { id: String },
    /// Print the compact index (id, description, contexts); no bodies.
    Registry {
        #[arg(long, default_value = "general")]
        context: String,
    },
    /// The built-in Harpe skill: print its JSON plan or write the source.
    Builtin {
        /// Actually write `.harpe/skills/harpe.md`; dry run otherwise.
        #[arg(long)]
        apply: bool,
        /// Replace a source that was edited by hand.
        #[arg(long)]
        force: bool,
    },
    /// Install skills in an agent's skill directory. Dry run by default.
    Install {
        #[arg(long, default_value = "general")]
        context: String,
        /// `opencode` has a verified default: .opencode/skills under the repo.
        #[arg(long, default_value = "opencode")]
        agent: String,
        /// Explicit skill root; required for agents without a convention.
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Actually write; without it only a JSON plan is printed.
        #[arg(long)]
        apply: bool,
        /// Replace a SKILL.md that is foreign or was edited by hand.
        #[arg(long)]
        force: bool,
        /// Acknowledge a deliberate destination outside the repository.
        #[arg(long)]
        allow_outside: bool,
    },
}

#[derive(Subcommand, Debug)]
enum GuardCommand {
    /// Check destinations without writing anything; prints JSON.
    Check {
        #[arg(long = "file")]
        files: Vec<PathBuf>,
        /// Acknowledge a deliberate write outside the repository.
        #[arg(long)]
        allow_outside: bool,
    },
    /// Print the declared deny-list as JSON.
    Rules,
    /// Restore one target from its Harpe backup; dry run unless --approve.
    Undo {
        /// File to restore from its single `.harpe-backup`.
        #[arg(long = "file")]
        file: PathBuf,
        /// Acknowledge a deliberate write outside the repository.
        #[arg(long)]
        allow_outside: bool,
        /// Explicit confirmation; without it nothing is written.
        #[arg(long)]
        approve: bool,
    },
}

#[derive(Subcommand, Debug)]
enum WorkflowCommand {
    /// Print the state and the rule that produced it, without writing files.
    State {
        /// Optional panel id; its profile filters file-derived evidence.
        #[arg(long)]
        panel: Option<String>,
        /// Repository root used to discover review candidates; read-only.
        #[arg(long, default_value = ".")]
        repo: PathBuf,
    },
    /// Print the one valid next step as JSON; never executes or writes.
    Next {
        /// Optional panel id; its profile filters file-derived evidence.
        #[arg(long)]
        panel: Option<String>,
        /// Repository root used to discover review candidates; read-only.
        #[arg(long, default_value = ".")]
        repo: PathBuf,
    },
    /// Package the step and the local delegation value into a paste-ready block.
    Handoff {
        /// Optional panel id; its profile filters file-derived evidence.
        #[arg(long)]
        panel: Option<String>,
        /// Repository root used to discover review candidates; read-only.
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Print only the handoff text instead of the JSON report.
        #[arg(long)]
        text: bool,
    },
    /// Join step, delegation value, trace and annotations into one paste-only block.
    Prompt {
        /// Optional panel id; its profile filters file-derived evidence.
        #[arg(long)]
        panel: Option<String>,
        /// Repository root used to discover review candidates; read-only.
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Print only the composed text instead of the JSON report.
        #[arg(long)]
        text: bool,
    },
}

// Check carries the CLI's flags and stays one variant: the enum is only a
// clap argument tree, never stored.
#[allow(clippy::large_enum_variant)]
#[derive(Subcommand, Debug)]
enum BrowserCommand {
    /// Headless check with CDP; prints the evidence path unless --json.
    Check {
        /// Only http/https; http outside loopback needs --allow-http.
        #[arg(long)]
        url: String,
        /// CSS selector to wait for; repeatable.
        #[arg(long = "wait-selector")]
        wait_selector: Vec<String>,
        /// Text to wait for; repeatable.
        #[arg(long = "wait-text")]
        wait_text: Vec<String>,
        /// Selector to wait for after the keys and before `--click-after`.
        #[arg(long = "wait-after-selector")]
        wait_after_selector: Vec<String>,
        /// Text to wait for after the keys and before `--click-after`.
        #[arg(long = "wait-after-text")]
        wait_after_text: Vec<String>,
        /// CSS selector that must exist at the end; repeatable.
        #[arg(long = "expect-selector")]
        expect_selector: Vec<String>,
        /// Text that must exist at the end; repeatable.
        #[arg(long = "expect-text")]
        expect_text: Vec<String>,
        /// Selector that must be rendered at the end; repeatable.
        #[arg(long = "expect-visible")]
        expect_visible: Vec<String>,
        /// Exact document title at the end; repeatable.
        #[arg(long = "expect-title")]
        expect_title: Vec<String>,
        /// Selector that must not be rendered at the end; repeatable.
        #[arg(long = "expect-hidden")]
        expect_hidden: Vec<String>,
        /// CSS selector to click with real pointer input, after the waits; repeatable.
        #[arg(long = "click")]
        click: Vec<String>,
        /// Key to press with real input (a letter, `?`, `Enter`, `Escape`, `Tab`…); repeatable.
        #[arg(long = "press")]
        press: Vec<String>,
        /// Selector to click after the keys (a row that appears once the page
        /// reacted to them); repeatable.
        #[arg(long = "click-after")]
        click_after: Vec<String>,
        /// Viewport coordinate `x,y` to click with real pointer input after
        /// `--click-after`; repeatable.
        #[arg(long = "click-at")]
        click_at: Vec<String>,
        /// Wait this many milliseconds after the keys, before the expectations.
        #[arg(long = "wait-ms", default_value_t = 0)]
        wait_ms: u64,
        /// Expected status of the final document.
        #[arg(long)]
        status: Option<u16>,
        /// Viewport WxH, within 320..=3840 x 240..=2160.
        #[arg(long, default_value = "1280x800")]
        viewport: String,
        /// Capture a PNG beside the JSON evidence.
        #[arg(long)]
        screenshot: bool,
        /// Candidate hash to compare with the current review candidate.
        #[arg(long)]
        candidate: Option<String>,
        /// Root with the config and the evidence directory.
        #[arg(long, default_value = ".harpe")]
        dir: PathBuf,
        /// Total deadline in seconds.
        #[arg(long, default_value_t = 30)]
        timeout: u64,
        /// Do not fail on console.error (still recorded).
        #[arg(long)]
        ignore_console: bool,
        /// Allow plain http outside loopback.
        #[arg(long)]
        allow_http: bool,
        /// Print only the evidence JSON on stdout.
        #[arg(long)]
        json: bool,
    },
    /// List saved browser evidence, newest first.
    List {
        /// Root with the config and the evidence directory.
        #[arg(long, default_value = ".harpe")]
        dir: PathBuf,
        /// Print a JSON array on stdout.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand, Debug)]
enum ProfileCommand {
    /// Print the project file, the effective plan and the file-derived cost.
    Show {
        /// Optional panel id; without it the project plan is shown.
        #[arg(long)]
        panel: Option<String>,
    },
    /// Set the project profile; the previous file is backed up.
    Set {
        /// `minimo`, `equilibrado` or `riguroso`.
        profile: String,
        /// Repository root used as the write boundary.
        #[arg(long, default_value = ".")]
        repo: PathBuf,
    },
    /// Set or clear one panel's override; `inherit` removes it.
    Panel {
        id: String,
        /// `off`, `inherit` or a profile name.
        mode: String,
        /// Repository root used as the write boundary.
        #[arg(long, default_value = ".")]
        repo: PathBuf,
    },
    /// Print the read-only cost counter without changing the profile.
    Cost,
}

#[derive(Subcommand, Debug)]
enum ProvidersCommand {
    /// Lista los runtimes alcanzables y sus modelos; no descarga ni ejecuta prompts.
    Detect {
        /// Directorio con `providers.json`; si falta, sólo se prueban los defaults.
        #[arg(long, default_value = ".harpe")]
        dir: PathBuf,
        /// Reporte `harpe-providers-detect/v1` en JSON.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand, Debug)]
enum ServerCommand {
    /// Run the daemon on the local control pipe.
    Serve {
        #[arg(long, default_value = protocol::DEFAULT_PIPE)]
        pipe: String,
    },
    /// List sessions held by the daemon.
    List {
        #[arg(long, default_value = protocol::DEFAULT_PIPE)]
        pipe: String,
    },
    /// Start a session: harpe server new -- cmd.exe /c echo HELLO
    New {
        #[arg(long, default_value = protocol::DEFAULT_PIPE)]
        pipe: String,
        #[arg(long)]
        cols: Option<u16>,
        #[arg(long)]
        rows: Option<u16>,
        /// Working directory for the child; defaults to the daemon's directory.
        /// A relative path is resolved against the caller's directory.
        #[arg(long)]
        cwd: Option<PathBuf>,
        /// Opt in to memory injection: inject a bounded digest at startup.
        #[arg(long)]
        memory_dir: Option<PathBuf>,
        /// Project profile root; with --memory-dir it supplies the defaults.
        #[arg(long)]
        profile_dir: Option<PathBuf>,
        /// Entries in the digest; overrides the profile (default: 10).
        #[arg(long)]
        memory_limit: Option<usize>,
        /// Total prompt budget in characters; overrides the profile (default: 2000).
        #[arg(long)]
        memory_max_chars: Option<usize>,
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    /// Create a delegated panel in an isolated worktree (one-shot token).
    Delegate {
        #[arg(long, default_value = protocol::DEFAULT_PIPE)]
        pipe: String,
        /// Parent session id; a delegated parent also needs --token.
        #[arg(long)]
        parent: String,
        #[arg(long)]
        token: Option<String>,
        #[arg(long)]
        worktree: PathBuf,
        #[arg(long)]
        repo: PathBuf,
        /// Allow a worktree inside the repo, with the confusion warning.
        #[arg(long)]
        allow_inside: bool,
        /// `explorar`, `paralelo` or `verificar`.
        #[arg(long)]
        reason: String,
        #[arg(long)]
        task: Option<String>,
        #[arg(long)]
        candidate: Option<String>,
        /// Read the bounded handoff from this file, written by `delegate apply`.
        #[arg(long)]
        prompt: PathBuf,
        /// Explicit confirmation; without it the daemon creates nothing.
        #[arg(long)]
        approve: bool,
        #[arg(long)]
        cols: Option<u16>,
        #[arg(long)]
        rows: Option<u16>,
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    /// Send keys to a delegated panel with its token and explicit approval.
    DelegateSend {
        #[arg(long, default_value = protocol::DEFAULT_PIPE)]
        pipe: String,
        #[arg(long)]
        id: String,
        #[arg(long)]
        token: String,
        #[arg(long)]
        approve: bool,
        /// Literal text sent as keys; the daemon receives it base64-encoded.
        #[arg(long)]
        data: String,
    },
    /// Close a session; delegated panels need --token and --approve.
    Close {
        #[arg(long, default_value = protocol::DEFAULT_PIPE)]
        pipe: String,
        id: String,
        #[arg(long)]
        token: Option<String>,
        #[arg(long)]
        approve: bool,
    },
    /// Close a delegated panel and remove its worktree; needs --token and --approve.
    Retire {
        #[arg(long, default_value = protocol::DEFAULT_PIPE)]
        pipe: String,
        id: String,
        #[arg(long)]
        token: Option<String>,
        #[arg(long)]
        approve: bool,
    },
    /// Attach the daemon-side viewer (Ctrl+Shift+Q detaches).
    Attach {
        #[arg(long, default_value = protocol::DEFAULT_PIPE)]
        pipe: String,
        id: String,
        /// Required for a delegated panel; ignored for human sessions.
        #[arg(long)]
        token: Option<String>,
        #[arg(long, default_value_t = 120)]
        cols: u16,
        #[arg(long, default_value_t = 40)]
        rows: u16,
        #[arg(long, default_value_t = 60)]
        fps: u16,
    },
    /// Show scrollback and process statistics for a session.
    Stats {
        #[arg(long, default_value = protocol::DEFAULT_PIPE)]
        pipe: String,
        id: String,
    },
    /// Ask the daemon to shut down gracefully.
    Shutdown {
        #[arg(long, default_value = protocol::DEFAULT_PIPE)]
        pipe: String,
    },
}

fn main() -> Result<()> {
    // The mux state machine is huge in debug builds: with the default 1 MB
    // stack even `--version` overflows before parsing. Give the CLI a roomier
    // thread instead of shrinking the feature set.
    let thread = std::thread::Builder::new()
        .name("harpe".to_owned())
        .stack_size(16 * 1024 * 1024)
        .spawn(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(4)
                .enable_all()
                .build()?
                .block_on(cli_main())
        })?;
    match thread.join() {
        Ok(result) => result,
        Err(_) => anyhow::bail!("el hilo principal terminó con pánico"),
    }
}

async fn cli_main() -> Result<()> {
    match Cli::parse().command {
        Command::View {
            command,
            record,
            stats,
            fps,
            scrollback,
        } => {
            let stats_value = run(ViewOptions {
                command,
                cols: 80,
                rows: 24,
                fps,
                scrollback_lines: scrollback,
                record,
                max_ms: None,
            })?;
            if let Some(path) = stats {
                write_json(&path, &stats_value)?;
            } else {
                eprintln!("{}", serde_json::to_string(&stats_value)?);
            }
            Ok(())
        }
        Command::Replay { input, out, stats } => {
            let report = run_replay(&input, out.as_deref(), stats.as_deref(), 1)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            Ok(())
        }
        Command::Agents {
            pipe,
            interval_ms,
            workflow_dir,
            repo,
        } => {
            run_agents(
                &pipe,
                std::time::Duration::from_millis(interval_ms),
                &workflow_dir,
                &repo,
            )
            .await
        }
        Command::Serve {
            pipe,
            dir,
            port,
            token,
            open,
            allow_input,
            allow_resize,
            allow_write,
            allow_start,
            allow_github,
            panel_tokens,
            project,
        } => {
            harpe_tui::serve::run(harpe_tui::serve::ServeOptions {
                pipe,
                dir,
                port,
                token,
                open,
                allow_input,
                allow_resize,
                allow_write,
                allow_start,
                allow_github,
                panel_tokens,
                projects: project,
            })
            .await
        }
        Command::Mux {
            pipe,
            fps,
            prefix,
            layout,
            tabs,
            tokens: token_args,
            plain,
            notify,
            no_notify,
            severity,
            profile_dir,
            memory_dir,
            restore_layout,
            ids,
        } => {
            // Validate before connecting or entering raw mode: a malformed
            // token must fail as a normal CLI error, not leave the TUI half up.
            if restore_layout && (!tabs.is_empty() || !ids.is_empty()) {
                anyhow::bail!("--restore-layout no se combina con --tab ni ids de sesión");
            }
            let mut tokens = parse_token_bindings(&token_args)?;
            let prefix = Prefix::parse(&prefix)?;
            let layout = LayoutMode::parse(&layout).unwrap_or_default();
            // `--plain` wins over both notification flags: the notifier is not
            // even constructed in that mode.
            let notify_mode = if plain {
                None
            } else if notify {
                Some(NotifyMode::On)
            } else if no_notify {
                Some(NotifyMode::Off)
            } else {
                Some(NotifyMode::Auto)
            };
            let specs = resolve_tabs(&pipe, tabs, ids).await?;
            run_mux(
                &pipe,
                specs,
                layout,
                prefix,
                fps,
                plain,
                severity,
                profile_dir,
                memory_dir,
                restore_layout,
                notify_mode,
                &mut tokens,
            )
            .await
        }
        Command::Memory { dir, command } => {
            let store = MemoryStore::new(dir);
            match command {
                MemoryCommand::Init => {
                    println!("{}", store.init()?.display());
                    Ok(())
                }
                MemoryCommand::Add {
                    title,
                    kind,
                    why,
                    tags,
                    body,
                    body_file,
                } => {
                    if body.is_some() && body_file.is_some() {
                        bail!("use either --body or --body-file, not both");
                    }
                    let body = match body_file {
                        Some(path) => std::fs::read_to_string(&path)
                            .with_context(|| format!("read {}", path.display()))?,
                        None => body.unwrap_or_default(),
                    };
                    let entry = store.add(&AddRequest {
                        title,
                        kind,
                        why,
                        tags,
                        body,
                        now: std::time::SystemTime::now(),
                    })?;
                    println!("{}", serde_json::to_string_pretty(&entry)?);
                    Ok(())
                }
                MemoryCommand::Search { query, tag, limit } => {
                    let hits = store.search(&query, tag.as_deref(), limit)?;
                    println!("{}", serde_json::to_string_pretty(&hits)?);
                    Ok(())
                }
                MemoryCommand::Show { id } => {
                    print!("{}", store.get(&id)?.to_markdown());
                    Ok(())
                }
                MemoryCommand::Context { limit, max_chars } => {
                    print!("{}", store.context(limit, max_chars)?);
                    Ok(())
                }
            }
        }
        Command::Commands { dir, repo, command } => {
            use harpe_tui::commands::{self, CommandDef, Variable, SCHEMA};
            match command {
                CommandCommand::List { json } => {
                    let doc = commands::load(&dir)?;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&doc)?);
                    } else {
                        for cmd in &doc.commands {
                            let vars: Vec<String> = cmd
                                .variables
                                .iter()
                                .map(|variable| {
                                    if variable.required {
                                        variable.name.clone()
                                    } else {
                                        format!("{}={}", variable.name, variable.default)
                                    }
                                })
                                .collect();
                            let extra = if vars.is_empty() {
                                String::new()
                            } else {
                                format!(" · [{}]", vars.join(", "))
                            };
                            println!("{} · {} · {}{}", cmd.id, cmd.name, cmd.description, extra);
                        }
                    }
                    Ok(())
                }
                CommandCommand::Show { id, json } => {
                    let doc = commands::load(&dir)?;
                    let cmd = doc
                        .commands
                        .iter()
                        .find(|cmd| cmd.id == id)
                        .with_context(|| format!("no existe el comando {id}"))?;
                    if json {
                        println!("{}", serde_json::to_string_pretty(cmd)?);
                    } else {
                        println!("{}", cmd.id);
                        println!("{}", cmd.name);
                        if !cmd.description.is_empty() {
                            println!("{}", cmd.description);
                        }
                        for variable in &cmd.variables {
                            let kind = if variable.required {
                                "requerida"
                            } else {
                                "opcional"
                            };
                            println!("var {} ({kind}) = {}", variable.name, variable.default);
                        }
                        println!("{}", cmd.command);
                    }
                    Ok(())
                }
                CommandCommand::Add {
                    id,
                    name,
                    command: text,
                    description,
                    vars,
                } => {
                    let mut doc = commands::load(&dir)?;
                    if doc.commands.iter().any(|cmd| cmd.id == id) {
                        anyhow::bail!("el comando {id} ya existe");
                    }
                    let mut variables = Vec::new();
                    for raw in vars {
                        let (key, default) = raw
                            .split_once('=')
                            .map_or((raw.as_str(), None), |(key, value)| (key, Some(value)));
                        variables.push(Variable {
                            name: key.to_owned(),
                            required: default.is_none(),
                            default: default.unwrap_or_default().to_owned(),
                        });
                    }
                    doc.commands.push(CommandDef {
                        id,
                        name,
                        command: text,
                        description: description.unwrap_or_default(),
                        variables,
                    });
                    if doc.schema != SCHEMA {
                        doc.schema = SCHEMA.to_owned();
                    }
                    let path = commands::write(&repo, &dir, &doc)?;
                    println!("{}", path.display());
                    Ok(())
                }
                CommandCommand::Remove { id } => {
                    let mut doc = commands::load(&dir)?;
                    let before = doc.commands.len();
                    doc.commands.retain(|cmd| cmd.id != id);
                    if doc.commands.len() == before {
                        anyhow::bail!("no existe el comando {id}");
                    }
                    let path = commands::write(&repo, &dir, &doc)?;
                    println!("{}", path.display());
                    Ok(())
                }
            }
        }
        Command::Tasks { dir, command } => {
            let store = TaskStore::new(dir);
            match command {
                TaskCommand::Init => {
                    println!("{}", store.init()?.display());
                    Ok(())
                }
                TaskCommand::Plan {
                    title,
                    understanding,
                    risk,
                    resumable,
                    spec,
                    spec_file,
                } => {
                    if spec.is_some() && spec_file.is_some() {
                        bail!("use either --spec or --spec-file, not both");
                    }
                    let spec = match spec_file {
                        Some(path) => std::fs::read_to_string(&path)
                            .with_context(|| format!("read {}", path.display()))?,
                        None => spec.unwrap_or_default(),
                    };
                    let request = TaskRequest {
                        title,
                        understanding: understanding.parse::<Understanding>()?,
                        risk: risk.parse::<Risk>()?,
                        resumable_from_diff: resumable,
                        spec,
                        now: std::time::SystemTime::now(),
                    };
                    let plan = store.create(&request)?;
                    println!("{}", serde_json::to_string_pretty(&plan)?);
                    Ok(())
                }
                TaskCommand::List => {
                    let docs = store.list()?;
                    println!("{}", serde_json::to_string_pretty(&docs)?);
                    Ok(())
                }
                TaskCommand::Show { id } => {
                    print!("{}", store.get(&id)?.to_markdown());
                    Ok(())
                }
                TaskCommand::Update {
                    id,
                    advance,
                    pending,
                } => {
                    let doc = store.update(&id, advance.as_deref(), pending.as_deref())?;
                    print!("{}", doc.to_markdown());
                    Ok(())
                }
                TaskCommand::Prompt { id } => {
                    println!("{}", store.prompt(&id)?);
                    Ok(())
                }
            }
        }
        Command::Receipts { dir, command } => {
            let store = ReceiptStore::new(dir);
            match command {
                ReceiptCommand::Check {
                    repo,
                    config,
                    paths,
                } => {
                    let repo = repo.unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
                    let config_path =
                        config.unwrap_or_else(|| repo.join(".harpe").join("checks.json"));
                    let raw = std::fs::read_to_string(&config_path).with_context(|| {
                        format!("read {}; create it or pass --config", config_path.display())
                    })?;
                    let config: ChecksConfig = serde_json::from_str(&raw)
                        .with_context(|| format!("parse {}", config_path.display()))?;
                    let paths = harpe_receipts::candidate_paths(&repo, &paths)?;
                    if paths.is_empty() {
                        bail!(
                            "no candidate files found; pass --path or run inside a git repository"
                        );
                    }
                    let receipt =
                        store.create(&repo, &paths, &config, std::time::SystemTime::now())?;
                    println!("{}", serde_json::to_string_pretty(&receipt)?);
                    Ok(())
                }
                ReceiptCommand::List => {
                    println!("{}", serde_json::to_string_pretty(&store.list()?)?);
                    Ok(())
                }
                ReceiptCommand::Show { id } => {
                    println!("{}", serde_json::to_string_pretty(&store.get(&id)?)?);
                    Ok(())
                }
            }
        }
        Command::Review { dir, command } => match command {
            ReviewCommand::Rules => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&ReviewConfig::load(&dir)?)?
                );
                Ok(())
            }
            ReviewCommand::Classify {
                repo,
                paths,
                config,
            } => {
                let (paths, config) = review_context(&repo, &paths, config, &dir)?;
                let assessment = harpe_review::assess(&repo, &paths, &config)?;
                println!("{}", serde_json::to_string_pretty(&assessment)?);
                Ok(())
            }
            ReviewCommand::Plan {
                repo,
                paths,
                config,
                checks,
            } => {
                let (paths, config) = review_context(&repo, &paths, config, &dir)?;
                let checks = read_checks(&repo, checks)?;
                let assessment = harpe_review::assess(&repo, &paths, &config)?;
                let review = harpe_review::plan(&assessment, &checks);
                println!("{}", serde_json::to_string_pretty(&review)?);
                Ok(())
            }
            ReviewCommand::Freeze {
                repo,
                paths,
                config,
                checks,
                approve,
            } => {
                let paths = harpe_receipts::candidate_paths(&repo, &paths)?;
                let config = match config {
                    Some(path) => ReviewConfig::read_file(&path)?,
                    None => ReviewConfig::load(&dir)?,
                };
                let checks = read_checks(&repo, checks)?;
                let request = rdd::FreezeRequest {
                    repo,
                    paths,
                    config,
                    checks,
                };
                let frozen = rdd::freeze(&dir, &request, approve)?;
                println!("{}", serde_json::to_string_pretty(&frozen)?);
                Ok(())
            }
            ReviewCommand::Ack {
                candidate,
                repo,
                paths,
                config,
                findings,
                note,
                approve,
            } => {
                let paths = harpe_receipts::candidate_paths(&repo, &paths)?;
                let config = match config {
                    Some(path) => ReviewConfig::read_file(&path)?,
                    None => ReviewConfig::load(&dir)?,
                };
                let request = rdd::AckRequest {
                    repo,
                    paths,
                    config,
                    candidate,
                    findings: rdd::FindingsCount::parse(findings.as_deref())?,
                    note,
                };
                let acknowledged = rdd::ack(&dir, &request, approve)?;
                println!("{}", serde_json::to_string_pretty(&acknowledged)?);
                Ok(())
            }
            ReviewCommand::Prompt {
                repo,
                paths,
                config,
                checks,
            } => {
                let (paths, config) = review_context(&repo, &paths, config, &dir)?;
                let checks = read_checks(&repo, checks)?;
                let assessment = harpe_review::assess(&repo, &paths, &config)?;
                let review = harpe_review::plan(&assessment, &checks);
                print!("{}", harpe_review::render_prompt(&review));
                Ok(())
            }
            ReviewCommand::Annotate {
                repo,
                paths,
                config,
                checks,
                candidate,
                findings,
                task,
                text,
            } => {
                let (paths, config) = review_context(&repo, &paths, config, &dir)?;
                let checks = read_checks(&repo, checks)?;
                let found = harpe_review::Findings::read_file(&findings)?;
                let input = harpe_review::AnnotationRequest {
                    repo,
                    dir,
                    config,
                    checks,
                    paths,
                    candidate,
                    findings: found,
                    task,
                };
                let report = harpe_review::annotate(&input)?;
                if text {
                    print!("{}", report.handoff);
                } else {
                    println!("{}", serde_json::to_string_pretty(&report)?);
                }
                Ok(())
            }
        },
        Command::Delegate { repo, dir, command } => {
            let request_for = |options: &DelegateOptions| {
                // An explicit `--path` list is the operator's and is never
                // widened; otherwise the real working tree is frozen, and only
                // `--no-candidate` keeps the old empty candidate.
                let paths = if !options.paths.is_empty() {
                    options.paths.clone()
                } else if options.no_candidate {
                    Vec::new()
                } else {
                    delegation_candidate_paths(&repo)
                };
                DelegateRequest {
                    repo: repo.clone(),
                    dir: dir.clone(),
                    task: options.task.clone(),
                    reason: options.reason.clone(),
                    worktree: options.worktree.clone(),
                    allow_inside: options.allow_inside,
                    depth: options.depth,
                    panels: options.panels,
                    paths,
                }
            };
            match command {
                DelegateCommand::Reasons => {
                    println!("{}", serde_json::to_string_pretty(&delegation_reasons())?);
                    Ok(())
                }
                DelegateCommand::Plan(options) => {
                    let outcome = plan_delegation(&request_for(&options))?;
                    println!("{}", serde_json::to_string_pretty(&outcome)?);
                    Ok(())
                }
                DelegateCommand::Prompt(options) => {
                    let outcome = plan_delegation(&request_for(&options))?;
                    print!("{}", outcome.prompt);
                    Ok(())
                }
                DelegateCommand::Check(options) => {
                    let outcome = plan_delegation(&request_for(&options))?;
                    println!("{}", serde_json::to_string_pretty(&outcome)?);
                    Ok(())
                }
                DelegateCommand::Apply { options, approve } => {
                    let outcome = apply_delegation(&request_for(&options), approve)?;
                    println!("{}", serde_json::to_string_pretty(&outcome)?);
                    Ok(())
                }
                DelegateCommand::Remove { worktree, approve } => {
                    let outcome = remove_delegation(&repo, &dir, &worktree, approve)?;
                    println!("{}", serde_json::to_string_pretty(&outcome)?);
                    Ok(())
                }
                DelegateCommand::Prune {
                    approve,
                    include_unknown,
                    text,
                } => {
                    let report = prune_delegation(&repo, &dir, approve, include_unknown)?;
                    if text {
                        print!("{}", report.text);
                    } else {
                        println!("{}", serde_json::to_string_pretty(&report)?);
                    }
                    Ok(())
                }
                DelegateCommand::Outcome {
                    worktree,
                    candidate,
                    verdict,
                    note,
                } => {
                    let verdict = DelegationVerdict::parse(&verdict)?;
                    let outcome =
                        record_delegation(&dir, &worktree, candidate.as_deref(), verdict, &note)?;
                    println!("{}", serde_json::to_string_pretty(&outcome)?);
                    Ok(())
                }
                DelegateCommand::Value => {
                    let report = delegation_value(&dir)?;
                    println!("{}", serde_json::to_string_pretty(&report)?);
                    Ok(())
                }
                DelegateCommand::Trace {
                    worktree,
                    candidate,
                    text,
                } => {
                    let report = delegation_trace(&dir, worktree.as_deref(), candidate.as_deref())?;
                    if text {
                        print!("{}", report.text);
                    } else {
                        println!("{}", serde_json::to_string_pretty(&report)?);
                    }
                    Ok(())
                }
                DelegateCommand::List { text } => {
                    let inventory = delegation_list(&dir)?;
                    if text {
                        print!("{}", inventory.text);
                    } else {
                        println!("{}", serde_json::to_string_pretty(&inventory)?);
                    }
                    Ok(())
                }
            }
        }
        Command::Instructions { dir, command } => {
            let store = InstructionStore::new(&dir);
            match command {
                InstructionCommand::Init => {
                    println!("{}", store.init()?.display());
                    Ok(())
                }
                InstructionCommand::Add {
                    title,
                    why,
                    contexts,
                    body,
                } => {
                    let entry = store.add(&InstructionRequest {
                        title,
                        why,
                        contexts,
                        body,
                    })?;
                    println!("{}", serde_json::to_string_pretty(&entry)?);
                    Ok(())
                }
                InstructionCommand::List => {
                    println!("{}", serde_json::to_string_pretty(&store.list()?)?);
                    Ok(())
                }
                InstructionCommand::Show { id } => {
                    print!("{}", store.get(&id)?.to_markdown());
                    Ok(())
                }
                InstructionCommand::Render { context } => {
                    let entries = store.list()?;
                    let text = digest(&entries, &context, harpe_instructions::MAX_DIGEST_CHARS);
                    print!("{}", render_block(&text, &context));
                    Ok(())
                }
                InstructionCommand::Install {
                    context,
                    agent,
                    file,
                    apply,
                    force,
                    allow_outside,
                } => {
                    let target = resolve_target(&agent, file.as_deref())?;
                    let repo = std::env::current_dir()?;
                    harpe_guard::require_safe(&repo, &target, allow_outside)?;
                    let entries = store.list()?;
                    let text = digest(&entries, &context, harpe_instructions::MAX_DIGEST_CHARS);
                    let block = render_block(&text, &context);
                    let existing = match std::fs::read_to_string(&target) {
                        Ok(text) => text,
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
                        Err(error) => {
                            return Err(error)
                                .with_context(|| format!("read {}", target.display()));
                        }
                    };
                    let result = apply_block(&existing, &block, force)?;
                    if apply {
                        if let Some(backup) = harpe_guard::backup(&target)? {
                            eprintln!("backup previo en {}", backup.display());
                        }
                        let name = target
                            .file_name()
                            .and_then(|name| name.to_str())
                            .context("invalid instruction file name")?;
                        let temporary = target.with_file_name(format!(".{name}.harpe-tmp"));
                        std::fs::write(&temporary, &result)
                            .with_context(|| format!("write {}", temporary.display()))?;
                        if let Err(error) = std::fs::rename(&temporary, &target) {
                            let _ = std::fs::remove_file(&temporary);
                            return Err(error)
                                .with_context(|| format!("publish {}", target.display()));
                        }
                        eprintln!("bloque instalado en {}", target.display());
                    } else {
                        print!("{result}");
                        eprintln!("dry run; pasa --apply para escribir {}", target.display());
                    }
                    Ok(())
                }
            }
        }
        Command::Skills { dir, command } => {
            let store = SkillStore::new(&dir);
            match command {
                SkillCommand::Init => {
                    println!("{}", store.init()?.display());
                    Ok(())
                }
                SkillCommand::Add {
                    title,
                    description,
                    why,
                    contexts,
                    body,
                } => {
                    let skill = store.add(&SkillRequest {
                        title,
                        description,
                        why,
                        contexts,
                        body,
                    })?;
                    println!("{}", serde_json::to_string_pretty(&skill)?);
                    Ok(())
                }
                SkillCommand::List => {
                    println!("{}", serde_json::to_string_pretty(&store.list()?)?);
                    Ok(())
                }
                SkillCommand::Show { id } => {
                    print!("{}", store.get(&id)?.to_markdown());
                    Ok(())
                }
                SkillCommand::Render { id } => {
                    print!("{}", render_skill(&store.get(&id)?)?);
                    Ok(())
                }
                SkillCommand::Registry { context } => {
                    let entries = store.list()?;
                    let chosen = select_skills(&entries, &context);
                    let owned: Vec<_> = chosen.into_iter().cloned().collect();
                    println!("{}", serde_json::to_string_pretty(&registry(&owned))?);
                    Ok(())
                }
                SkillCommand::Builtin { apply, force } => {
                    let skill = builtin_skill();
                    let target = store.root().join(format!("{BUILTIN_ID}.md"));
                    if !apply {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&serde_json::json!({
                                "id": BUILTIN_ID,
                                "target": target,
                                "body_chars": skill.body.chars().count(),
                            }))?
                        );
                        return Ok(());
                    }
                    let repo = std::env::current_dir()?;
                    let check = harpe_guard::require_safe(&repo, &target, false)?;
                    let target = check.path;
                    if let Some(parent) = target.parent() {
                        std::fs::create_dir_all(parent)
                            .with_context(|| format!("create {}", parent.display()))?;
                    }
                    let existing = match std::fs::read_to_string(&target) {
                        Ok(text) => Some(text),
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                        Err(error) => {
                            return Err(error)
                                .with_context(|| format!("read {}", target.display()));
                        }
                    };
                    if let Some(raw) = &existing {
                        match parse_skill(BUILTIN_ID, raw) {
                            Ok(current) if builtin_matches(&current) => {
                                println!("sin cambios");
                                return Ok(());
                            }
                            Ok(_) if !force => {
                                bail!(
                                    "el skill {BUILTIN_ID} fue editado; usa --force para \
                                     sobrescribirlo"
                                );
                            }
                            Ok(_) => {}
                            Err(_) if !force => {
                                bail!(
                                    "el archivo {} no es un skill de Harpe; usa --force",
                                    target.display()
                                );
                            }
                            Err(_) => {}
                        }
                    }
                    let text = builtin_markdown();
                    if let Some(backup) = harpe_guard::backup(&target)? {
                        eprintln!("backup previo en {}", backup.display());
                    }
                    let name = target
                        .file_name()
                        .and_then(|name| name.to_str())
                        .context("invalid skill file name")?;
                    let temporary = target.with_file_name(format!(".{name}.harpe-tmp"));
                    std::fs::write(&temporary, &text)
                        .with_context(|| format!("write {}", temporary.display()))?;
                    if let Err(error) = std::fs::rename(&temporary, &target) {
                        let _ = std::fs::remove_file(&temporary);
                        return Err(error).with_context(|| format!("publish {}", target.display()));
                    }
                    println!("{}", target.display());
                    Ok(())
                }
                SkillCommand::Install {
                    context,
                    agent,
                    dir,
                    apply,
                    force,
                    allow_outside,
                } => {
                    let root = resolve_root(&agent, dir.as_deref())?;
                    let entries = store.list()?;
                    let chosen = select_skills(&entries, &context);
                    if chosen.is_empty() {
                        bail!("ningún skill para el contexto '{context}'");
                    }
                    let repo = std::env::current_dir()?;
                    if !apply {
                        let plan: Vec<_> = chosen
                            .iter()
                            .map(|skill| {
                                serde_json::json!({
                                    "id": skill.id,
                                    "target": root.join(&skill.id).join("SKILL.md"),
                                    "body_chars": skill.body.chars().count(),
                                })
                            })
                            .collect();
                        println!("{}", serde_json::to_string_pretty(&plan)?);
                        eprintln!("dry run; pasa --apply para escribir {}", root.display());
                        return Ok(());
                    }
                    for skill in chosen {
                        let relative = root.join(&skill.id).join("SKILL.md");
                        let check = harpe_guard::require_safe(&repo, &relative, allow_outside)?;
                        let target = check.path;
                        if let Some(parent) = target.parent() {
                            std::fs::create_dir_all(parent)
                                .with_context(|| format!("create {}", parent.display()))?;
                        }
                        let existing = match std::fs::read_to_string(&target) {
                            Ok(text) => Some(text),
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                            Err(error) => {
                                return Err(error)
                                    .with_context(|| format!("read {}", target.display()));
                            }
                        };
                        let text = apply_skill(existing.as_deref(), skill, force)?;
                        if let Some(backup) = harpe_guard::backup(&target)? {
                            eprintln!("backup previo en {}", backup.display());
                        }
                        let name = target
                            .file_name()
                            .and_then(|name| name.to_str())
                            .context("invalid skill file name")?;
                        let temporary = target.with_file_name(format!(".{name}.harpe-tmp"));
                        std::fs::write(&temporary, &text)
                            .with_context(|| format!("write {}", temporary.display()))?;
                        if let Err(error) = std::fs::rename(&temporary, &target) {
                            let _ = std::fs::remove_file(&temporary);
                            return Err(error)
                                .with_context(|| format!("publish {}", target.display()));
                        }
                        eprintln!("skill instalado en {}", target.display());
                    }
                    Ok(())
                }
            }
        }
        Command::Compat { pipe, dir, text } => {
            let report = harpe_tui::compat::report(&pipe, &dir).await?;
            let newer = report.daemon.state == "newer";
            if text {
                print!("{}", harpe_tui::compat::text(&report));
            } else {
                println!("{}", serde_json::to_string_pretty(&report)?);
            }
            std::io::stdout().flush()?;
            if newer {
                std::process::exit(1);
            }
            Ok(())
        }
        Command::Guard { repo, command } => match command {
            GuardCommand::Check {
                files,
                allow_outside,
            } => {
                let report = harpe_guard::diagnose(&repo, &files, allow_outside)?;
                println!("{}", serde_json::to_string_pretty(&report)?);
                Ok(())
            }
            GuardCommand::Rules => {
                println!("{}", serde_json::to_string_pretty(&harpe_guard::rules())?);
                Ok(())
            }
            GuardCommand::Undo {
                file,
                allow_outside,
                approve,
            } => {
                let report = harpe_guard::undo(&repo, &file, allow_outside, approve)?;
                println!("{}", serde_json::to_string_pretty(&report)?);
                Ok(())
            }
        },
        Command::Workflow { dir, command } => match command {
            WorkflowCommand::State { panel, repo } => {
                let config = ProfileConfig::load(&dir)?;
                let (workflow, workflow_error) = WorkflowConfig::load(&dir);
                if let Some(error) = &workflow_error {
                    eprintln!("aviso: workflow.json: {error}");
                }
                let plan = config.plan(panel.as_deref());
                let mut inputs = observe_rdd(&dir, &repo, &plan);
                inputs.ack_required = workflow.gates.ack_required;
                let decision = harpe_workflow::derive_with(&inputs, &workflow);
                let review = if plan.review_required {
                    observe_review(&repo, &dir)
                } else {
                    ReviewStatus::Off
                };
                let review_candidate = match &review {
                    ReviewStatus::Ready(view) => Some(view.candidate.clone()),
                    _ => None,
                };
                let annotations = if plan.review_required {
                    observe_annotations(&dir, review_candidate.as_deref())
                } else {
                    AnnotationStatus::Off
                };
                let trace = if plan.notices {
                    observe_trace(&dir)
                } else {
                    TraceStatus::Off
                };
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "state": decision.state.to_string(),
                        "rule": decision.rule,
                        "profile": plan.label(),
                        "agent_state": inputs.agent_state,
                        "open_tasks": inputs.open_tasks,
                        "decision_pending": inputs.decision_pending,
                        "latest_receipt_verdict": inputs.latest_receipt_verdict,
                        "current_candidate": inputs.current_candidate,
                        "receipt_candidate": inputs.receipt_candidate,
                        "ack": inputs.ack,
                        "ack_required": workflow.gates.ack_required,
                        "review_on": inputs.review_on,
                        "review": review,
                        "annotations": annotations,
                        "trace": trace,
                    }))?
                );
                Ok(())
            }
            WorkflowCommand::Next { panel, repo } => {
                let config = ProfileConfig::load(&dir)?;
                let (workflow, workflow_error) = WorkflowConfig::load(&dir);
                if let Some(error) = &workflow_error {
                    eprintln!("aviso: workflow.json: {error}");
                }
                let plan = config.plan(panel.as_deref());
                let mut inputs = observe_rdd(&dir, &repo, &plan);
                inputs.ack_required = workflow.gates.ack_required;
                let step = harpe_workflow::next_with(&inputs, &workflow);
                let review = if plan.review_required {
                    observe_review(&repo, &dir)
                } else {
                    ReviewStatus::Off
                };
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "schema": NEXT_SCHEMA,
                        "state": step.state.to_string(),
                        "rule": step.rule,
                        "kind": step.kind,
                        "label": step.label,
                        "command": step.command,
                        "prompt": step.prompt,
                        "automatic": step.automatic,
                        "human_decision": step.human_decision,
                        "profile": plan.label(),
                        "inputs": {
                            "agent_state": inputs.agent_state,
                            "open_tasks": inputs.open_tasks,
                            "decision_pending": inputs.decision_pending,
                            "latest_receipt_verdict": inputs.latest_receipt_verdict,
                            "current_candidate": inputs.current_candidate,
                            "receipt_candidate": inputs.receipt_candidate,
                            "ack": inputs.ack,
                            "ack_required": workflow.gates.ack_required,
                        },
                        "review": review,
                    }))?
                );
                Ok(())
            }
            WorkflowCommand::Handoff { panel, repo, text } => {
                let config = ProfileConfig::load(&dir)?;
                let (workflow, workflow_error) = WorkflowConfig::load(&dir);
                if let Some(error) = &workflow_error {
                    eprintln!("aviso: workflow.json: {error}");
                }
                let plan = config.plan(panel.as_deref());
                let mut inputs = observe_rdd(&dir, &repo, &plan);
                inputs.ack_required = workflow.gates.ack_required;
                let step = harpe_workflow::next_with(&inputs, &workflow);
                let value = delegation_summary(&delegation_value(&dir)?);
                let report = workflow_handoff(&step, &value);
                if text {
                    println!("{}", report.handoff);
                    return Ok(());
                }
                let review = if plan.review_required {
                    observe_review(&repo, &dir)
                } else {
                    ReviewStatus::Off
                };
                let mut json = serde_json::to_value(&report)?;
                if let Some(object) = json.as_object_mut() {
                    object.insert("profile".to_owned(), serde_json::json!(plan.label()));
                    object.insert(
                        "inputs".to_owned(),
                        serde_json::json!({
                            "agent_state": inputs.agent_state,
                            "open_tasks": inputs.open_tasks,
                            "decision_pending": inputs.decision_pending,
                            "latest_receipt_verdict": inputs.latest_receipt_verdict,
                            "current_candidate": inputs.current_candidate,
                            "receipt_candidate": inputs.receipt_candidate,
                            "ack": inputs.ack,
                            "ack_required": workflow.gates.ack_required,
                        }),
                    );
                    object.insert("review".to_owned(), serde_json::to_value(&review)?);
                }
                println!("{}", serde_json::to_string_pretty(&json)?);
                Ok(())
            }
            WorkflowCommand::Prompt { panel, repo, text } => {
                let config = ProfileConfig::load(&dir)?;
                let (workflow, workflow_error) = WorkflowConfig::load(&dir);
                if let Some(error) = &workflow_error {
                    eprintln!("aviso: workflow.json: {error}");
                }
                let plan = config.plan(panel.as_deref());
                let mut inputs = observe_for(&dir, &plan);
                inputs.ack_required = workflow.gates.ack_required;
                let step = harpe_workflow::next_with(&inputs, &workflow);
                let value = delegation_summary(&delegation_value(&dir)?);
                let review = if plan.review_required {
                    observe_review(&repo, &dir)
                } else {
                    ReviewStatus::Off
                };
                let review_candidate = match &review {
                    ReviewStatus::Ready(view) => Some(view.candidate.clone()),
                    _ => None,
                };
                let annotations = if plan.review_required {
                    observe_annotations(&dir, review_candidate.as_deref())
                } else {
                    AnnotationStatus::Off
                };
                let trace = if plan.notices {
                    observe_trace(&dir)
                } else {
                    TraceStatus::Off
                };
                let report = compose_prompt(&step, &value, &annotations, &trace, &plan.label());
                if text {
                    println!("{}", report.prompt);
                    return Ok(());
                }
                let mut json = serde_json::to_value(&report)?;
                if let Some(object) = json.as_object_mut() {
                    object.insert(
                        "inputs".to_owned(),
                        serde_json::json!({
                            "agent_state": inputs.agent_state,
                            "open_tasks": inputs.open_tasks,
                            "decision_pending": inputs.decision_pending,
                            "latest_receipt_verdict": inputs.latest_receipt_verdict,
                            "current_candidate": inputs.current_candidate,
                            "receipt_candidate": inputs.receipt_candidate,
                            "ack": inputs.ack,
                        }),
                    );
                }
                println!("{}", serde_json::to_string_pretty(&json)?);
                Ok(())
            }
        },
        Command::Keys { view, prefix } => {
            let views = match view {
                KeysView::Mux => vec![KeyView::Mux],
                KeysView::Agents => vec![KeyView::Agents],
                KeysView::Viewer => vec![KeyView::Viewer],
                KeysView::All => vec![KeyView::Mux, KeyView::Agents, KeyView::Viewer],
            };
            print!("{}", keys_text(&views, &prefix));
            Ok(())
        }
        Command::Browser { command } => match command {
            BrowserCommand::Check {
                url,
                wait_selector,
                wait_text,
                wait_after_selector,
                wait_after_text,
                expect_selector,
                expect_text,
                expect_visible,
                expect_hidden,
                expect_title,
                click,
                press,
                click_after,
                click_at,
                wait_ms,
                status,
                viewport,
                screenshot,
                candidate,
                dir,
                timeout,
                ignore_console,
                allow_http,
                json,
            } => {
                let viewport = match harpe_tui::browser::parse_viewport(&viewport) {
                    Ok(viewport) => viewport,
                    Err(reason) => {
                        eprintln!("{reason}");
                        std::process::exit(2);
                    }
                };
                let url = match harpe_tui::browser::parse_url(&url, allow_http) {
                    Ok(url) => url,
                    Err(reason) => {
                        eprintln!("{reason}");
                        std::process::exit(2);
                    }
                };
                if timeout == 0 {
                    eprintln!("--timeout debe ser mayor que cero");
                    std::process::exit(2);
                }
                let mut waits = Vec::new();
                waits.extend(
                    wait_selector
                        .into_iter()
                        .map(harpe_tui::browser::Wait::Selector),
                );
                waits.extend(wait_text.into_iter().map(harpe_tui::browser::Wait::Text));
                let mut waits_after = Vec::new();
                waits_after.extend(
                    wait_after_selector
                        .into_iter()
                        .map(harpe_tui::browser::Wait::Selector),
                );
                waits_after.extend(
                    wait_after_text
                        .into_iter()
                        .map(harpe_tui::browser::Wait::Text),
                );
                let mut expects = Vec::new();
                expects.extend(
                    expect_selector
                        .into_iter()
                        .map(harpe_tui::browser::Expect::Selector),
                );
                expects.extend(
                    expect_text
                        .into_iter()
                        .map(harpe_tui::browser::Expect::Text),
                );
                expects.extend(
                    expect_visible
                        .into_iter()
                        .map(harpe_tui::browser::Expect::Visible),
                );
                expects.extend(
                    expect_hidden
                        .into_iter()
                        .map(harpe_tui::browser::Expect::Hidden),
                );
                expects.extend(
                    expect_title
                        .into_iter()
                        .map(harpe_tui::browser::Expect::Title),
                );
                let mut presses = Vec::new();
                for raw in press {
                    match harpe_tui::browser::Key::parse(&raw) {
                        Ok(key) => presses.push(key),
                        Err(reason) => {
                            eprintln!("{reason}");
                            std::process::exit(2);
                        }
                    }
                }
                let mut clicks_at = Vec::new();
                for raw in click_at {
                    match harpe_tui::browser::parse_click_at(&raw) {
                        Ok(point) => clicks_at.push(point),
                        Err(reason) => {
                            eprintln!("{reason}");
                            std::process::exit(2);
                        }
                    }
                }
                let options = harpe_tui::browser::CheckOptions {
                    url,
                    waits,
                    waits_after,
                    expects,
                    clicks: click,
                    presses,
                    clicks_after: click_after,
                    clicks_at,
                    wait_ms,
                    status,
                    viewport,
                    screenshot,
                    candidate,
                    dir,
                    timeout: std::time::Duration::from_secs(timeout),
                    ignore_console,
                };
                match harpe_tui::browser::check(options).await {
                    harpe_tui::browser::Outcome::Unverifiable(reason) => {
                        eprintln!("{reason}");
                        std::process::exit(2);
                    }
                    harpe_tui::browser::Outcome::Checked(written) => {
                        if let Some(warning) = harpe_tui::browser::stale_warning(
                            written.evidence.candidate.as_deref(),
                            written.evidence.stale,
                        ) {
                            eprintln!("aviso: {warning}");
                        }
                        if json {
                            println!("{}", serde_json::to_string_pretty(&written.evidence)?);
                        } else {
                            println!(
                                "{}  {}  {} ms",
                                if written.evidence.ok { "ok" } else { "fallo" },
                                written.evidence.final_url,
                                written.evidence.duration_ms
                            );
                            if !written.evidence.title.is_empty() {
                                println!("  título: {}", written.evidence.title);
                            }
                            println!(
                                "  consola: {}  red: {}",
                                written.evidence.console.len(),
                                written.evidence.network.len()
                            );
                            for check in &written.evidence.checks {
                                println!(
                                    "  {} {}: {}",
                                    check.kind,
                                    check.value,
                                    if check.ok { "ok" } else { "fallo" }
                                );
                            }
                            for problem in &written.evidence.problems {
                                println!("  - {problem}");
                            }
                            println!("  evidencia: {}", written.json.display());
                            if let Some(png) = &written.png {
                                println!("  screenshot: {}", png.display());
                            }
                        }
                        std::process::exit(if written.evidence.ok { 0 } else { 1 });
                    }
                }
            }
            BrowserCommand::List { dir, json } => {
                let (listed, warnings) = harpe_tui::browser::evidence::list(&dir);
                for warning in warnings {
                    eprintln!("aviso: {warning}");
                }
                if json {
                    let mut items = Vec::new();
                    for item in &listed {
                        let mut value = serde_json::to_value(&item.evidence)?;
                        if let Some(object) = value.as_object_mut() {
                            object.insert(
                                "path".to_owned(),
                                serde_json::json!(item.path.display().to_string()),
                            );
                            if let Some(name) = &item.evidence.screenshot {
                                object.insert(
                                    "png".to_owned(),
                                    serde_json::json!(item
                                        .path
                                        .with_file_name(name)
                                        .display()
                                        .to_string()),
                                );
                            }
                        }
                        items.push(value);
                    }
                    println!("{}", serde_json::to_string_pretty(&items)?);
                } else if listed.is_empty() {
                    println!("sin evidencia de browser");
                } else {
                    for item in &listed {
                        let evidence = &item.evidence;
                        let host = harpe_tui::browser::sanitize_network(&evidence.url).0;
                        let candidate = evidence
                            .candidate
                            .as_deref()
                            .map(|value| value.chars().take(8).collect::<String>())
                            .filter(|value| !value.is_empty())
                            .unwrap_or_else(|| "-".to_owned());
                        println!(
                            "{}  {}  {}  {}  {}  {}{}",
                            evidence.at,
                            host,
                            if evidence.ok { "ok" } else { "fallo" },
                            candidate,
                            if evidence.stale { "stale" } else { "vigente" },
                            item.path.display(),
                            evidence
                                .screenshot
                                .as_deref()
                                .map(|name| format!(
                                    "  {}",
                                    item.path.with_file_name(name).display()
                                ))
                                .unwrap_or_default()
                        );
                    }
                }
                Ok(())
            }
        },
        Command::Profile { dir, command } => match command {
            ProfileCommand::Show { panel } => {
                let config = ProfileConfig::load(&dir)?;
                let cost = CostReport::read(&dir)?;
                let plan = config.plan(panel.as_deref());
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "config": config,
                        "plan": plan,
                        "pieces": plan.pieces(),
                        "cost": cost,
                        "enabled_bytes": plan.enabled_bytes(&cost),
                    }))?
                );
                Ok(())
            }
            ProfileCommand::Set { profile, repo } => {
                let mut config = ProfileConfig::load(&dir)?;
                config.set_project(Profile::parse(&profile)?);
                save_profile_config(&repo, &dir, &config)?;
                println!("{}", serde_json::to_string_pretty(&config)?);
                Ok(())
            }
            ProfileCommand::Panel { id, mode, repo } => {
                let mut config = ProfileConfig::load(&dir)?;
                config.set_panel(&id, PanelMode::parse(&mode)?);
                save_profile_config(&repo, &dir, &config)?;
                println!("{}", serde_json::to_string_pretty(&config)?);
                Ok(())
            }
            ProfileCommand::Cost => {
                let cost = CostReport::read(&dir)?;
                println!("{}", serde_json::to_string_pretty(&cost)?);
                Ok(())
            }
        },
        Command::Update { check, json } => {
            if !check {
                let reason = "por ahora sólo existe `harpe update --check`";
                eprintln!("{reason}");
                if json {
                    println!("{}", update_error_json(reason)?);
                }
                std::process::exit(2);
            }
            match harpe_tui::update::check() {
                Ok(report) => {
                    if json {
                        println!("{}", serde_json::to_string_pretty(&report)?);
                    } else {
                        print!("{}", harpe_tui::update::text(&report));
                    }
                    std::io::stdout().flush()?;
                    Ok(())
                }
                Err(reason) => {
                    // The human reason goes to stderr; `--json` keeps stdout
                    // machine-readable with `status: "error"`.
                    eprintln!("{reason}");
                    if json {
                        println!("{}", update_error_json(&reason)?);
                    }
                    std::process::exit(2);
                }
            }
        }
        Command::Providers { command } => match command {
            ProvidersCommand::Detect { dir, json } => {
                match harpe_tui::providers_detect::detect(&dir) {
                    Ok(report) => {
                        if json {
                            println!("{}", serde_json::to_string_pretty(&report)?);
                        } else {
                            print!("{}", report.text());
                        }
                        std::io::stdout().flush()?;
                        Ok(())
                    }
                    Err(reason) => {
                        // Only a declared but invalid providers.json lands here.
                        eprintln!("{reason}");
                        std::process::exit(2);
                    }
                }
            }
        },
        Command::Server { command } => match command {
            ServerCommand::Serve { pipe } => daemon::run(&pipe).await,
            ServerCommand::List { pipe } => client::list(&pipe).await,
            ServerCommand::New {
                pipe,
                cols,
                rows,
                cwd,
                memory_dir,
                profile_dir,
                memory_limit,
                memory_max_chars,
                command,
            } => {
                let (limit, max_chars) = match profile_dir {
                    Some(dir) => ProfileConfig::load(&dir)?
                        .plan(None)
                        .memory_budget(memory_limit, memory_max_chars),
                    None => (
                        memory_limit.unwrap_or(10),
                        memory_max_chars.unwrap_or(2_000),
                    ),
                };
                let cwd = match cwd {
                    Some(path) if path.is_absolute() => Some(path),
                    Some(path) => {
                        Some(std::env::current_dir().context("resolve --cwd")?.join(path))
                    }
                    None => None,
                };
                let command = with_memory(command, memory_dir.as_deref(), limit, max_chars)?;
                client::new(&pipe, &command, cols, rows, cwd.as_deref()).await
            }
            ServerCommand::Delegate {
                pipe,
                parent,
                token,
                worktree,
                repo,
                allow_inside,
                reason,
                task,
                candidate,
                prompt,
                approve,
                cols,
                rows,
                command,
            } => {
                let handoff = std::fs::read_to_string(&prompt)
                    .with_context(|| format!("read {}", prompt.display()))?;
                let params = serde_json::json!({
                    "id": parent,
                    "token": token,
                    "worktree": worktree,
                    "repo": repo,
                    "allow_inside": allow_inside,
                    "command": command,
                    "prompt": handoff,
                    "reason": reason,
                    "task": task,
                    "candidate": candidate,
                    "approve": approve,
                    "cols": cols,
                    "rows": rows,
                });
                client::delegate(&pipe, params).await
            }
            ServerCommand::DelegateSend {
                pipe,
                id,
                token,
                approve,
                data,
            } => client::delegate_send(&pipe, &id, &token, &data, approve).await,
            ServerCommand::Close {
                pipe,
                id,
                token,
                approve,
            } => client::close_with(&pipe, &id, token.as_deref(), approve).await,
            ServerCommand::Retire {
                pipe,
                id,
                token,
                approve,
            } => client::retire(&pipe, &id, token.as_deref(), approve).await,
            ServerCommand::Attach {
                pipe,
                id,
                token,
                cols,
                rows,
                fps,
            } => {
                client::attach_view_with_token(&pipe, &id, token.as_deref(), cols, rows, fps).await
            }
            ServerCommand::Stats { pipe, id } => client::stats(&pipe, &id).await,
            ServerCommand::Shutdown { pipe } => client::shutdown(&pipe).await,
        },
    }
}

/// Write the project profile through the same guardrail used by instructions
/// and skills, keeping one backup before an existing file is replaced.
fn save_profile_config(repo: &Path, dir: &Path, config: &ProfileConfig) -> Result<()> {
    let relative = panel_path(dir);
    let check = harpe_guard::require_safe(repo, &relative, false)?;
    if let Some(backup) = harpe_guard::backup(&check.path)? {
        eprintln!("backup previo en {}", backup.display());
    }
    let path = config.write(dir)?;
    eprintln!("perfil guardado en {}", path.display());
    Ok(())
}

/// Candidate files, rules and check names for one review command. No check is
/// executed here: the motor only reads names so the plan can name the next step.
fn review_context(
    repo: &Path,
    extra: &[String],
    config: Option<PathBuf>,
    dir: &Path,
) -> Result<(Vec<String>, ReviewConfig)> {
    let paths = harpe_receipts::candidate_paths(repo, extra)?;
    if paths.is_empty() {
        bail!("no candidate files found; pass --path or run inside a git repository");
    }
    let config = match config {
        Some(path) => ReviewConfig::read_file(&path)?,
        None => ReviewConfig::load(dir)?,
    };
    Ok((paths, config))
}

/// Check names are only read for `plan` and `prompt`; `classify` does not need
/// them and must not fail because an unrelated checks file is malformed.
fn read_checks(repo: &Path, checks: Option<PathBuf>) -> Result<ChecksConfig> {
    let path = checks.unwrap_or_else(|| repo.join(".harpe").join("checks.json"));
    match std::fs::read_to_string(&path) {
        Ok(raw) => serde_json::from_str(&raw).with_context(|| format!("parse {}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(ChecksConfig {
            checks: Vec::new(),
            findings: Vec::new(),
        }),
        Err(error) => Err(error).with_context(|| format!("read {}", path.display())),
    }
}

/// `status: "error"` envelope printed by `harpe update --check --json` when the
/// query could not run. It keeps stdout parseable even on the exit-2 path and
/// keeps every field of the declared schema.
fn update_error_json(reason: &str) -> Result<String> {
    Ok(serde_json::to_string_pretty(&serde_json::json!({
        "schema": harpe_tui::update::SCHEMA,
        "current": harpe_tui::update::CURRENT,
        "latest": serde_json::Value::Null,
        "status": "error",
        "url": serde_json::Value::Null,
        "remote": harpe_tui::update::resolve_remote(),
        "error": reason,
    }))?)
}

fn write_json<T: serde::Serialize>(path: &std::path::Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(value)?;
    std::fs::write(path, text).with_context(|| format!("write {}", path.display()))
}
