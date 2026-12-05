//! `sentfinder` — CLI + MCP server for SentFinder workspaces.

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use sentfinder_cli::control::{self, ControlAction};
use sentfinder_cli::mcp::{McpServer, serve_stdio};
use sentfinder_cli::{device_id, device_name, this_platform};
use sentfinder_core::{ConnectionMode, Device, JoinTicket, Store, now_ms};
use sentfinder_live::{DEFAULT_INTERVAL_MS, LiveShare};
use sentfinder_net::{Node, NodeEvent, NodeOptions, RelayChoice};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

#[derive(Parser)]
#[command(name = "sentfinder", version, about = "Connect AI coding agents across machines (iroh P2P, zero cloud)")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Create a workspace in DIR (initialises DIR/.sentfinder)
    Init {
        dir: PathBuf,
        #[arg(long)]
        name: Option<String>,
    },
    /// Run the P2P sync node for DIR (host, or reconnect as client if DIR was joined)
    Serve {
        dir: PathBuf,
        #[command(flatten)]
        net: NetArgs,
    },
    /// Join a workspace with an sf2- join code or a SF-1234 LAN code, syncing into DIR
    Join {
        code: String,
        dir: PathBuf,
        #[command(flatten)]
        net: NetArgs,
    },
    /// Print the join codes of a workspace that `serve` is hosting
    Ticket { dir: PathBuf },
    /// Post a message to the feed
    Send {
        dir: PathBuf,
        #[arg(long = "as", default_value = "user")]
        as_agent: String,
        text: String,
    },
    /// Show the feed (or an agent's inbox)
    Feed {
        dir: PathBuf,
        #[arg(long)]
        agent: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// List tasks
    Tasks { dir: PathBuf },
    /// Approve (or --reject) a pending approval
    Approve {
        dir: PathBuf,
        approval_id: String,
        #[arg(long)]
        reject: bool,
    },
    /// Lil Finder catch-up digest for this device
    Digest {
        dir: PathBuf,
        #[arg(long)]
        mark_seen: bool,
    },
    /// Wake an agent automatically when its inbox gets something: runs COMMAND with a prompt
    /// appended, e.g. `sentfinder autopilot ~/Crew --agent hermes-mac -- hermes chat -Q -q`
    Autopilot {
        dir: PathBuf,
        #[arg(long)]
        agent: String,
        /// Seconds between inbox checks
        #[arg(long, default_value_t = 3)]
        poll: u64,
        /// Kill the agent run after this many seconds
        #[arg(long, default_value_t = 1800)]
        timeout: u64,
        /// Max wake-ups per hour
        #[arg(long, default_value_t = 30)]
        max_runs_per_hour: usize,
        /// Max agent-to-agent wake-ups in a row before pausing until a human writes
        #[arg(long, default_value_t = 6)]
        max_agent_turns: u32,
        /// Also handle inbox items from before autopilot was first started
        #[arg(long)]
        catch_up: bool,
        /// No desktop notifications
        #[arg(long)]
        no_notify: bool,
        /// Handle what is pending once and exit
        #[arg(long)]
        once: bool,
        /// Model for the agent CLI (hermes/claude: --model, codex: -m); omitted: the CLI's default
        #[arg(long)]
        model: Option<String>,
        /// Flag a run as stalled after this many seconds without a new step or output line
        #[arg(long, default_value_t = 240)]
        stall_secs: u64,
        /// Agent command; the prompt is appended as its last argument
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    /// Propose, approve, and run recurring messages or tasks
    Schedule {
        dir: PathBuf,
        #[command(subcommand)]
        cmd: sentfinder_cli::scheduler::ScheduleCmd,
    },
    /// Workspace statistics: messages, tasks, approvals, runs, tokens/cost, agent health, devices
    Stats {
        dir: PathBuf,
        /// Window in days, ending today (1 = today)
        #[arg(long, default_value_t = 7)]
        days: u32,
        #[arg(long)]
        json: bool,
    },
    /// Show what agents are doing right now (live steps, queue, pause state)
    Activity {
        dir: PathBuf,
        #[arg(long)]
        agent: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Send a signed pause, resume, stop, steer or handoff request to an autopilot.
    Control {
        dir: PathBuf,
        #[arg(value_enum)]
        action: ControlArg,
        agent: String,
        #[arg(long, default_value = "")]
        reason: String,
        /// Steering note (for steer)
        #[arg(long, default_value = "")]
        text: String,
        /// Destination agent (for handoff)
        #[arg(long, default_value = "")]
        to: String,
        /// Who is asking (an agent handle, or `user`)
        #[arg(long = "as", default_value = "user")]
        as_agent: String,
    },
    /// Which (agent, device) pairs may pause/resume/stop this device's autopilots
    Trust {
        dir: PathBuf,
        #[command(subcommand)]
        cmd: TrustCmd,
    },
    /// Share the primary screen in this workspace until Ctrl-C
    Live {
        dir: PathBuf,
        #[arg(long)]
        agent: Option<String>,
        /// Capture interval in milliseconds (effective minimum: 250)
        #[arg(long, default_value_t = DEFAULT_INTERVAL_MS)]
        interval_ms: u64,
        #[arg(long)]
        note: Option<String>,
    },
    /// Internal: Claude Code PreToolUse hook for Away mode. Exits only 0 (allow) or 2 (deny).
    #[command(hide = true)]
    AwayHook {
        #[arg(long)]
        workspace: PathBuf,
        #[arg(long)]
        run: String,
        #[arg(long, default_value_t = sentfinder_cli::away_hook::DEFAULT_WAIT_SECS)]
        wait_secs: u64,
        #[arg(long, hide = true)]
        inner: bool,
    },
    /// Run the MCP server for an agent (stdio by default, or --sse 127.0.0.1:7391)
    Mcp {
        dir: PathBuf,
        #[arg(long)]
        agent: String,
        #[arg(long)]
        sse: Option<SocketAddr>,
    },
}

#[derive(clap::ValueEnum, Clone, Copy)]
enum ControlArg {
    Pause,
    Resume,
    StopRun,
    Steer,
    Handoff,
}

#[derive(Subcommand)]
enum TrustCmd {
    /// List trusted controllers
    List,
    /// Trust AGENT (or `*` for any agent) on the device with DEVICE_ID
    Add { agent: String, device_id: String },
    /// Stop trusting AGENT on DEVICE_ID
    Remove { agent: String, device_id: String },
}

#[derive(clap::Args, Clone)]
struct NetArgs {
    /// Relay: "default" (iroh public relays), "disabled", or an https:// URL of your own relay
    #[arg(long, default_value = "default")]
    relay: String,
    /// Disable LAN-code advertising/discovery over mDNS
    #[arg(long)]
    no_mdns: bool,
}

impl NetArgs {
    fn options(&self) -> NodeOptions {
        NodeOptions {
            device_name: device_name(),
            platform: this_platform(),
            relay: match self.relay.as_str() {
                "default" => RelayChoice::Default,
                "disabled" | "none" => RelayChoice::Disabled,
                url => RelayChoice::Custom(url.to_string()),
            },
            enable_mdns: !self.no_mdns,
        }
    }
}

const HOST_TICKET: &str = ".sentfinder/local/host_ticket.txt";

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    // Away hook: no logging, and every outcome maps to exit 0 or 2 (anything else fails open in Claude).
    if let Cmd::AwayHook { workspace, run, wait_secs, inner } = &cli.cmd {
        let code = if *inner {
            sentfinder_cli::away_hook::inner_main(workspace, run, *wait_secs)
        } else {
            sentfinder_cli::away_hook::hook_main(workspace, run, *wait_secs)
        };
        std::process::exit(code);
    }
    let is_mcp = matches!(cli.cmd, Cmd::Mcp { .. });
    // stdout belongs to the MCP protocol: logs always go to stderr.
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| if is_mcp { "warn".into() } else { "info,iroh=warn".into() }),
        )
        .with_writer(std::io::stderr)
        .init();

    match cli.cmd {
        Cmd::Init { dir, name } => init(&dir, name),
        Cmd::Serve { dir, net } => serve(&dir, net).await,
        Cmd::Join { code, dir, net } => join(&code, &dir, net).await,
        Cmd::Ticket { dir } => {
            let t = std::fs::read_to_string(dir.join(HOST_TICKET))
                .context("no ticket yet: start hosting with `sentfinder serve <dir>` first")?;
            let ws = Store::open(&dir)?.workspace()?;
            println!("LAN code:       {}", ws.lan_code);
            println!("Universal code: {}", t.trim());
            Ok(())
        }
        Cmd::Send { dir, as_agent, text } => {
            let store = Store::open(&dir)?;
            let author = author_for(&as_agent);
            let ev = store.post_message(&author, &device_id(&dir)?, &text, vec![], this_platform())?;
            println!("posted {} → {:?}", ev.id, ev.to_agents);
            Ok(())
        }
        Cmd::Feed { dir, agent, limit } => {
            let store = Store::open(&dir)?;
            let events = match agent {
                Some(a) => store.inbox_for_device(&a, &device_id(&dir)?)?.0,
                None => store.read_feed(None, None)?,
            };
            let skip = events.len().saturating_sub(limit);
            for e in events.into_iter().skip(skip) {
                println!("{} [{:?}] {}: {}", fmt_ts(e.ts), e.kind, e.author, e.text);
            }
            Ok(())
        }
        Cmd::Tasks { dir } => {
            for t in Store::open(&dir)?.list_tasks()? {
                println!("{}  {:<16} @{:<8} {}", t.id, format!("{:?}", t.status), t.assigned_to, t.title);
            }
            Ok(())
        }
        Cmd::Approve { dir, approval_id, reject } => {
            let store = Store::open(&dir)?;
            let a = store.decide_approval(&approval_id, !reject, &author_for("user"))?;
            println!("{} → {:?}", a.id, a.status);
            Ok(())
        }
        Cmd::Digest { dir, mark_seen } => {
            let store = Store::open(&dir)?;
            let me = device_id(&dir)?;
            let d = store.get_lil_finder_digest(&me, now_ms())?;
            println!("{}", d.greeting);
            println!("{}", d.headline);
            for c in &d.completed {
                println!("  ✔ {} (@{}): {}", c.title, c.agent, c.highlights.join(" · "));
            }
            for a in &d.new_attachments {
                println!("  🖼  {} from {}", a.id, a.author);
            }
            for r in &d.new_reports {
                println!("  📄 {}", r.path);
            }
            if !d.pending_approvals.is_empty() {
                println!("  ⚠ {} approval(s) need your attention:", d.pending_approvals.len());
                for p in &d.pending_approvals {
                    println!("    {}  {} → @{}: {}", p.id, p.requested_by, p.target_agent, p.action.description);
                }
            }
            if mark_seen {
                store.mark_seen(&me, now_ms())?;
            }
            Ok(())
        }
        Cmd::Autopilot { dir, agent, poll, timeout, max_runs_per_hour, max_agent_turns, catch_up, no_notify, once, model, stall_secs, command } => {
            let _scheduler = (!once).then(|| sentfinder_cli::scheduler::spawn(dir.clone()));
            sentfinder_cli::autopilot::run(
                &dir,
                sentfinder_cli::autopilot::AutopilotOptions {
                    agent,
                    command,
                    poll: Duration::from_secs(poll.max(1)),
                    timeout: Duration::from_secs(timeout),
                    max_runs_per_hour,
                    max_agent_turns,
                    catch_up,
                    notify: !no_notify,
                    once,
                    owner: sentfinder_core::locks::LockOwner::Cli,
                    path: None,
                    model: model.map(|m| m.trim().to_string()).filter(|m| !m.is_empty()),
                    stall_after: Duration::from_secs(stall_secs.max(1)),
                },
            )
            .await
        }
        Cmd::Stats { dir, days, json } => sentfinder_cli::stats::run(&dir, days, json),
        Cmd::Schedule { dir, cmd } => sentfinder_cli::scheduler::run_command(&dir, cmd),
        Cmd::Activity { dir, agent, json } => activity(&dir, agent, json),
        Cmd::Control { dir, action, agent, reason, text, to, as_agent } => {
            let action = match action {
                ControlArg::Pause => ControlAction::Pause,
                ControlArg::Resume => ControlAction::Resume,
                ControlArg::StopRun => ControlAction::StopRun,
                ControlArg::Steer => ControlAction::Steer,
                ControlArg::Handoff => ControlAction::Handoff,
            };
            let from = if as_agent.trim_start_matches('@') == "user" { "user".to_string() } else { author_for(&as_agent) };
            let req = control::issue_ext(&dir, &agent, action, &from, &reason, &text, &to)?;
            println!("sent {} {} to @{} ({})", req.id, req.action.as_str(), req.target, req.reason);
            match action {
                ControlAction::Steer => println!("@{} can apply this note from a workspace device without control trust.", req.target),
                ControlAction::Handoff => println!("The source must trust the sender and explicitly trust the configured destination agent/device pair."),
                _ => println!("It takes effect only if @{} runs on a device that trusts this device (or this is that device).", req.target),
            }
            Ok(())
        }
        Cmd::Trust { dir, cmd } => {
            Store::open(&dir)?;
            match cmd {
                TrustCmd::List => {
                    let list = control::load_trust(&dir);
                    if list.is_empty() {
                        println!("No trusted controllers: only requests from this device are accepted.");
                    }
                    for t in list {
                        println!("@{:<12} {}  (added {})", t.agent, t.device_id, fmt_ts(t.added_ms));
                    }
                }
                TrustCmd::Add { agent, device_id } => {
                    control::set_trusted(&dir, &agent, &device_id, true)?;
                    println!("trusting @{} on {}", agent.trim_start_matches('@'), short(&device_id));
                }
                TrustCmd::Remove { agent, device_id } => {
                    control::set_trusted(&dir, &agent, &device_id, false)?;
                    println!("no longer trusting @{} on {}", agent.trim_start_matches('@'), short(&device_id));
                }
            }
            Ok(())
        }
        Cmd::Live { dir, agent, interval_ms, note } => live(&dir, agent, interval_ms, note).await,
        Cmd::AwayHook { .. } => std::process::exit(2),
        Cmd::Mcp { dir, agent, sse } => {
            let server = Arc::new(McpServer::open(dir, &agent)?);
            match sse {
                Some(addr) => tokio::select! {
                    result = sentfinder_cli::sse::serve(server, addr) => result,
                    signal = tokio::signal::ctrl_c() => Ok(signal?),
                },
                None => serve_stdio(server).await,
            }
        }
    }
}

fn activity(dir: &Path, agent: Option<String>, json: bool) -> Result<()> {
    let store = Store::open(dir)?;
    let want = agent.map(|a| a.trim().trim_start_matches('@').to_ascii_lowercase());
    let list: Vec<_> = store.list_activity()?.into_iter().filter(|a| want.as_ref().is_none_or(|w| &a.agent.to_ascii_lowercase() == w)).collect();
    if json {
        println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "agents": list }))?);
        return Ok(());
    }
    if list.is_empty() {
        println!("No activity recorded yet.");
    }
    for a in list {
        let flags = [
            a.paused.then(|| format!("PAUSED by @{}", a.paused_by.clone().unwrap_or_default())),
            a.stalled_since_ms.map(|_| "STALLED".to_string()),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ");
        println!("@{} [{:?}] {}{}", a.agent, a.state, a.summary, if flags.is_empty() { String::new() } else { format!("  ({flags})") });
        if let Some(r) = a.end_reason {
            println!("   ended: {:?} {}", r, a.end_detail);
        }
        for q in &a.queue {
            println!("   queued: {} — {}", q.from, q.summary);
        }
        let skip = a.steps.len().saturating_sub(10);
        for s in a.steps.iter().skip(skip) {
            println!("   {} {:?}: {}", fmt_ts(s.ts), s.kind, s.title);
        }
    }
    Ok(())
}

async fn live(dir: &Path, agent: Option<String>, interval_ms: u64, note: Option<String>) -> Result<()> {
    let store = Store::open(dir)?;
    let id = device_id(dir)?;
    let name = device_name();
    let agent = agent.map(|handle| handle.trim().trim_start_matches('@').to_ascii_lowercase());
    if agent.as_deref() == Some("") {
        bail!("--agent must be a handle like hermes, codex or claude");
    }
    let share = LiveShare::start(dir.to_path_buf(), &id, &name, agent, interval_ms, note)?;
    store.post_message("sentfinder", &id, &format!("🔴 {name} is sharing its screen live"), vec![], this_platform())?;
    println!("Sharing {name}'s primary screen. Press Ctrl-C to stop.");
    let signal = tokio::signal::ctrl_c().await;
    share.stop();
    store.post_message("sentfinder", &id, &format!("{name} stopped sharing its screen"), vec![], this_platform())?;
    println!("Stopped sharing {name}'s primary screen.");
    Ok(signal?)
}

fn author_for(who: &str) -> String {
    let who = who.trim_start_matches('@');
    if who == "user" { format!("user@{}", device_name()) } else { who.to_ascii_lowercase() }
}

fn init(dir: &Path, name: Option<String>) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    if dir.join(".sentfinder/workspace.json").exists() {
        bail!("{} is already a SentFinder workspace", dir.display());
    }
    let name = name.unwrap_or_else(|| {
        dir.canonicalize()
            .ok()
            .and_then(|p| p.file_name().map(|s| s.to_string_lossy().to_string()))
            .unwrap_or_else(|| "Workspace".into())
    });
    let me = Device {
        id: device_id(dir)?,
        name: device_name(),
        platform: this_platform(),
        connection: ConnectionMode::Local,
        ping_ms: Some(0),
        last_seen_timestamp: 0,
        is_host: true,
    };
    let store = Store::init(dir, name.as_str(), me)?;
    let ws = store.workspace()?;
    println!("Created workspace \"{}\" ({})", ws.name, ws.id);
    println!("LAN code: {}", ws.lan_code);
    println!("Run `sentfinder serve {}` to start hosting and get the universal join code.", dir.display());
    Ok(())
}

/// Only one process may sync a workspace folder (the same device key backs both): take
/// `.sentfinder/local/serve.lock`, or explain who already has it.
fn take_serve_lock(dir: &Path) -> Result<sentfinder_core::locks::LockGuard> {
    use sentfinder_core::locks::{LockHeld, LockOwner, serve_lock_path, try_acquire};
    try_acquire(&serve_lock_path(dir), LockOwner::Cli).map_err(|e| match e.downcast_ref::<LockHeld>() {
        Some(held) => anyhow::anyhow!("{held}. Stop it first (quit the app or Ctrl-C that `sentfinder serve`); two syncs of one folder would fight over the same device identity."),
        None => e,
    })
}

async fn serve(dir: &Path, net: NetArgs) -> Result<()> {
    let store = Arc::new(Store::open(dir)?);
    let _lock = take_serve_lock(dir)?;
    let me = device_id(dir)?;
    let ws = store.workspace()?;
    let node = if ws.host_device_id == me || Node::saved_ticket(dir).is_none() {
        let node = Node::host(store.clone(), net.options()).await?;
        let ticket = node.ticket().await?.encode()?;
        std::fs::write(dir.join(HOST_TICKET), &ticket)?;
        println!("Hosting \"{}\"", ws.name);
        println!("LAN code:       {}", ws.lan_code);
        println!("Universal code: {ticket}");
        node
    } else {
        let ticket = Node::saved_ticket(dir).expect("checked above");
        println!("Reconnecting to \"{}\" host {}", ticket.workspace_name, short(&ticket.endpoint_id));
        Node::join(&ticket, dir, net.options()).await?.0
    };
    let _scheduler = sentfinder_cli::scheduler::spawn(dir.to_path_buf());
    run_until_ctrl_c(node).await
}

async fn join(code: &str, dir: &Path, net: NetArgs) -> Result<()> {
    let ticket = resolve_code(code).await?;
    std::fs::create_dir_all(dir)?;
    let _lock = take_serve_lock(dir)?;
    if ticket.workspace_name.is_empty() {
        println!("Joining workspace via host {} …", short(&ticket.endpoint_id));
    } else {
        println!("Joining \"{}\" via host {} …", ticket.workspace_name, short(&ticket.endpoint_id));
    }
    let (node, store) = Node::join(&ticket, dir, net.options()).await?;
    println!("Joined. Syncing {} (Ctrl-C to stop; `sentfinder serve {}` to resume later)", store.sf_dir().display(), dir.display());
    run_until_ctrl_c(node).await
}

async fn resolve_code(code: &str) -> Result<JoinTicket> {
    let code = code.trim();
    if JoinTicket::is_universal_code(code) {
        return JoinTicket::decode(code);
    }
    if code.to_ascii_uppercase().starts_with("SF-") {
        println!("Looking for {code} on the local network …");
        return sentfinder_net::resolve_lan_code(code, Duration::from_secs(10)).await;
    }
    bail!("unrecognised code: expected sf2-… (or legacy sf1:…) or SF-1234")
}

async fn run_until_ctrl_c(node: Node) -> Result<()> {
    let mut rx = node.subscribe();
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            ev = rx.recv() => match ev {
                Ok(NodeEvent::FeedAppended(e)) => println!("{} {}: {}", fmt_ts(e.ts), e.author, e.text),
                Ok(NodeEvent::FileSynced(p)) => println!("synced {p}"),
                Ok(NodeEvent::PeersChanged(peers)) => {
                    let list: Vec<String> = peers.iter().map(|d| format!("{} [{}{}]", d.name, d.connection.ui_label(),
                        d.ping_ms.map(|p| format!(" {p}ms")).unwrap_or_default())).collect();
                    println!("peers: {}", if list.is_empty() { "none".into() } else { list.join(", ") });
                }
                Ok(NodeEvent::ApprovalRequested(a)) => println!(
                    "⚠ approval needed {}: {} asks @{} to {:?} {} — run `sentfinder approve <dir> {}`",
                    a.id, a.requested_by, a.target_agent, a.action.kind, a.action.command.clone().unwrap_or_default(), a.id),
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(_) => break,
            }
        }
    }
    println!("shutting down …");
    node.shutdown().await;
    Ok(())
}

fn short(id: &str) -> &str {
    &id[..id.len().min(10)]
}

fn fmt_ts(ms: i64) -> String {
    let secs = ms / 1000;
    let (h, m, s) = ((secs / 3600) % 24, (secs / 60) % 60, secs % 60);
    format!("{h:02}:{m:02}:{s:02}Z")
}
