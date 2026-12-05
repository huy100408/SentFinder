//! Away-mode adapter for Claude Code's `PreToolUse` hook.
//!
//! Proven by live probes (Claude Code 2.1.331, see `PROOF` below): only exit code 2 or a
//! `permissionDecision:"deny"` JSON blocks a tool call. A hook crash, any other nonzero exit, a
//! hook timeout, and a missing hook binary all let the tool RUN. So the hook this module
//! generates is a two-process design whose outer process can only ever exit 0 (the inner process
//! said allow with the dedicated code) or 2 (everything else, including crash, abort, panic,
//! hang, bad input). The outer process kills the inner one before Claude's own hook timeout.
//!
//! Residual risks the supervisor must cover (they cannot be fixed from inside the hook):
//! the hook executable must exist (run [`selftest`] before launch), and the run must be launched
//! with [`refuse_claude_args`] clean, because `--bare` skips hooks.
use anyhow::{Context, Result, bail, ensure};
use sentfinder_core::orchestration::{
    EvidenceRef, GatePurpose, GateRequest, LocalGuard, LocalRecord, OrchestrationStore,
    evidence_manifest_hash,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Runner ids with a proven fail-closed native hook. `src-tauri` `AWAY_PROVEN_RUNNERS` mirrors this.
pub const PROVEN_RUNNERS: &[&str] = &["claude"];
/// Only this Claude Code version (and later 2.x) is accepted; probes ran on exactly 2.1.331.
pub const PROVEN_CLAUDE_VERSION: (u64, u64, u64) = (2, 1, 331);
pub const DEFAULT_WAIT_SECS: u64 = 180;
/// Inner-process "allow" exit code. Anything else the inner process does means deny.
pub const INNER_ALLOW: i32 = 10;
/// Claude's hook timeout is this many seconds longer than our internal deadline.
const HOOK_TIMEOUT_MARGIN: u64 = 30;
const MAX_STDIN: u64 = 1024 * 1024;

/// Live probe results this adapter relies on (Claude Code 2.1.331, haiku, logged-in claude.ai).
pub const PROOF: &str = "exit2 and deny-JSON block Bash/Write/MCP; allow-exit0 runs; \
exit1, exit3, python exception and hook timeout all FAIL OPEN; bypass flags do not skip hooks; \
--bare skips hooks (documented; probe was inconclusive: not logged in under --bare)";

// ───────────── version + launch policy ─────────────

pub fn parse_claude_version(output: &str) -> Option<(u64, u64, u64)> {
    let word = output.split_whitespace().next()?;
    let mut it = word.split('.');
    let v = (it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?);
    it.next().is_none().then_some(v)
}

pub fn claude_version_supported(v: (u64, u64, u64)) -> bool {
    v.0 == PROVEN_CLAUDE_VERSION.0 && v >= PROVEN_CLAUDE_VERSION
}

/// Run `<bin> --version` and require a proven version.
pub fn probe_claude_version(bin: &str) -> Result<(u64, u64, u64)> {
    probe_claude_version_env(bin, None)
}

/// Like [`probe_claude_version`] with an explicit `PATH` for the probe (autopilot's agent PATH).
pub fn probe_claude_version_env(bin: &str, path: Option<&str>) -> Result<(u64, u64, u64)> {
    let mut c = Command::new(bin);
    c.arg("--version").stdin(Stdio::null());
    if let Some(p) = path {
        c.env("PATH", p);
    }
    let out = c.output().with_context(|| format!("cannot run {bin}"))?;
    ensure!(out.status.success(), "{bin} --version failed");
    let text = String::from_utf8_lossy(&out.stdout);
    let v = parse_claude_version(&text).with_context(|| format!("unparseable version {:?}", text.trim()))?;
    ensure!(claude_version_supported(v), "Claude Code {}.{}.{} is not a proven Away version", v.0, v.1, v.2);
    Ok(v)
}

/// Is Away recorded as on for this workspace on this device? Reads the file `away_set` writes
/// (`.sentfinder/local/orchestration/v1/away.json`). Missing file, `enabled:false`, or another
/// workspace = off. A file that exists but cannot be understood counts as ON (fail closed).
pub fn away_enabled(root: &Path, workspace_id: &str) -> bool {
    let path = root.join(".sentfinder/local/orchestration/v1/away.json");
    let meta = match std::fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return false,
        Err(_) => return true,
        Ok(m) => m,
    };
    if !meta.is_file() || meta.len() > 64 * 1024 {
        return true;
    }
    let Some(v) = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else { return true };
    match (v.get("enabled").and_then(Value::as_bool), v.get("workspace_id").and_then(Value::as_str)) {
        (Some(false), _) => false,
        (Some(true), Some(w)) => w == workspace_id,
        _ => true,
    }
}

/// Flags that skip, replace or weaken hook enforcement. An Away run must not carry any.
pub fn refuse_claude_args(args: &[String]) -> Result<()> {
    const BAD: &[&str] = &[
        "--bare",
        "--dangerously-skip-permissions",
        "--allow-dangerously-skip-permissions",
        "--settings",
        "--setting-sources",
        "--permission-prompt-tool",
    ];
    let mut prev_perm_mode = false;
    for a in args {
        let flag = a.split('=').next().unwrap_or(a);
        if BAD.contains(&flag) {
            bail!("Away refuses {flag}: it can skip or replace the approval hook");
        }
        if prev_perm_mode || flag == "--permission-mode" {
            let val = if prev_perm_mode { a.as_str() } else { a.split_once('=').map_or("", |x| x.1) };
            if val.eq_ignore_ascii_case("bypassPermissions") {
                bail!("Away refuses --permission-mode bypassPermissions");
            }
        }
        prev_perm_mode = a == "--permission-mode";
    }
    Ok(())
}

fn shell_path(p: &Path) -> Result<String> {
    let s = p.to_string_lossy().replace('\\', "/");
    ensure!(
        !s.chars().any(|c| matches!(c, '"' | '$' | '`' | '\n' | '\r' | '\\' | '%' | '!')),
        "path contains characters unsafe for a hook command"
    );
    Ok(s)
}

/// `sentfinder away-hook --workspace <dir> --run <id>` as a quoted command line.
pub fn hook_command(exe: &Path, workspace: &Path, run: &str, wait_secs: u64) -> Result<String> {
    ensure!(
        !run.is_empty() && run.len() <= 64 && run.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
        "invalid run id"
    );
    Ok(format!(
        "\"{}\" away-hook --workspace \"{}\" --run {run} --wait-secs {wait_secs}",
        shell_path(exe)?,
        shell_path(workspace)?
    ))
}

/// Settings JSON for `claude --settings <file>`. `disableAllHooks:false` so a lower-precedence
/// project/user setting cannot turn the hook off.
pub fn generate_settings(exe: &Path, workspace: &Path, run: &str, wait_secs: u64) -> Result<Value> {
    ensure!((1..=590).contains(&wait_secs), "wait must be 1..=590 seconds");
    Ok(json!({
        "disableAllHooks": false,
        "hooks": {"PreToolUse": [{
            "matcher": "*",
            "hooks": [{"type": "command", "command": hook_command(exe, workspace, run, wait_secs)?,
                       "timeout": wait_secs + HOOK_TIMEOUT_MARGIN}]
        }]}
    }))
}

// ───────────── input, canonical hash ─────────────

#[derive(Debug, Clone)]
pub struct HookInput {
    pub tool_name: String,
    pub tool_input: Value,
    pub cwd: String,
}

pub fn parse_input(bytes: &[u8]) -> Result<HookInput> {
    let v: Value = serde_json::from_slice(bytes)?;
    if let Some(ev) = v.get("hook_event_name").and_then(Value::as_str) {
        ensure!(ev == "PreToolUse", "unexpected hook event");
    }
    let tool_name = v.get("tool_name").and_then(Value::as_str).context("missing tool_name")?.to_string();
    ensure!(!tool_name.is_empty(), "empty tool_name");
    let tool_input = v.get("tool_input").cloned().context("missing tool_input")?;
    let cwd = v.get("cwd").and_then(Value::as_str).context("missing cwd")?.to_string();
    Ok(HookInput { tool_name, tool_input, cwd })
}

fn canonical(v: &Value) -> Value {
    match v {
        Value::Array(a) => Value::Array(a.iter().map(canonical).collect()),
        Value::Object(m) => {
            let sorted: BTreeMap<_, _> = m.iter().map(|(k, v)| (k.clone(), canonical(v))).collect();
            Value::Object(sorted.into_iter().collect())
        }
        o => o.clone(),
    }
}

/// SHA-256 over a domain-tagged canonical JSON of (tool_name, tool_input, cwd).
pub fn action_hash(input: &HookInput) -> String {
    let doc = canonical(&json!({"tool_name": input.tool_name, "tool_input": input.tool_input, "cwd": input.cwd}));
    let mut h = Sha256::new();
    h.update(b"sentfinder-away-action-v1\n");
    h.update(serde_json::to_vec(&doc).unwrap_or_default());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

// ───────────── classification ─────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Class {
    Safe,
    Sensitive(String),
}

fn sens(why: &str) -> Class {
    Class::Sensitive(why.into())
}

const SECRET_MARKERS: &[&str] = &[
    ".env", "id_rsa", "id_ed25519", "id_ecdsa", ".ssh", ".aws", ".gnupg", ".npmrc", ".netrc", ".pypirc", ".kube",
    ".docker", "credential", "secret", ".pem", ".key", ".p12", ".pfx", ".keystore", "token", "passwd", "shadow",
];
const PROTECTED_DIRS: &[&str] = &[".git", ".sentfinder", ".claude"];

fn secretish(s: &str) -> bool {
    let l = s.to_ascii_lowercase();
    SECRET_MARKERS.iter().any(|m| l.contains(m))
}

/// Lexically normalise `p` against `cwd`, then canonicalise the deepest existing ancestor so
/// symlinks/junctions cannot smuggle a path out of the workspace.
fn resolve(p: &str, cwd: &Path) -> Option<PathBuf> {
    let raw = Path::new(p);
    let joined = if raw.is_absolute() { raw.to_path_buf() } else { cwd.join(raw) };
    let mut norm = PathBuf::new();
    for c in joined.components() {
        match c {
            Component::ParentDir => {
                if !norm.pop() {
                    return None;
                }
            }
            Component::CurDir => {}
            other => norm.push(other.as_os_str()),
        }
    }
    let mut existing = norm.clone();
    let mut tail = Vec::new();
    while !existing.exists() {
        tail.push(existing.file_name()?.to_os_string());
        if !existing.pop() {
            return None;
        }
    }
    let mut out = existing.canonicalize().ok()?;
    for t in tail.into_iter().rev() {
        out.push(t);
    }
    Some(out)
}

const PROTECTED_FILES: &[&str] = &[
    "package.json", "cargo.toml", "build.rs", "conftest.py", "makefile", "gnumakefile", "justfile", "setup.py", "setup.cfg",
    "pyproject.toml", "pytest.ini", "tox.ini", "noxfile.py", "sitecustomize.py", "dockerfile", "go.mod", "go.sum",
    "cargo.lock", "package-lock.json", "yarn.lock", "pnpm-lock.yaml", "poetry.lock", "uv.lock", "pipfile", "pipfile.lock",
    "composer.json", "gemfile", "rakefile", "tsconfig.json",
];

/// Names that make a Write/Edit change how later builds, tests or tools execute code.
fn protected_file(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    PROTECTED_FILES.contains(&l.as_str()) || l.contains(".config.") || l.ends_with(".pth")
}

fn has_parent_dir(p: &str) -> bool {
    p.split(['/', '\\']).any(|c| c == "..")
}

/// Read: protected dirs and secret-like names. Write: additionally any dot component and
/// build/config files. A `..` anywhere is refused outright (no lexical-before-symlink games).
fn path_class(p: &str, cwd: &Path, ws: &Path, writing: bool) -> Class {
    if p.is_empty() || p.contains('\0') {
        return sens("empty or invalid path");
    }
    if has_parent_dir(p) {
        return sens("path contains '..'");
    }
    let Some(full) = resolve(p, cwd) else { return sens("unresolvable path") };
    let Ok(root) = ws.canonicalize() else { return sens("workspace unavailable") };
    let Ok(rel) = full.strip_prefix(&root) else { return sens("path outside the workspace") };
    for c in rel.components() {
        let name = c.as_os_str().to_string_lossy();
        if secretish(&name) {
            return sens("credential/secret-like path");
        }
        if PROTECTED_DIRS.iter().any(|d| name.eq_ignore_ascii_case(d)) {
            return sens("protected directory (.git/.sentfinder/.claude)");
        }
        if writing && name.starts_with('.') {
            return sens("write to a dot-path (config surface)");
        }
        if writing && protected_file(&name) {
            return sens("write to a build/config file that later runs as code");
        }
    }
    Class::Safe
}

/// Explicit relative path with no dot components, for Grep/Glob/LS.
fn explicit_rel(p: Option<&str>, cwd: &Path, ws: &Path) -> Result<String, Class> {
    let Some(p) = p.filter(|p| !p.is_empty()) else { return Err(sens("search without an explicit path")) };
    if Path::new(p).is_absolute() || p.starts_with(['/', '\\']) || p.contains(':') {
        return Err(sens("search path must be relative"));
    }
    if p.split(['/', '\\']).any(|c| c.starts_with('.') && c != ".") {
        return Err(sens("search path has a dot component"));
    }
    match path_class(p, cwd, ws, false) {
        Class::Safe => Ok(p.to_string()),
        c => Err(c),
    }
}

/// A glob/pattern that cannot reach outside, at dot paths, or at secret-like names.
fn glob_ok(g: &str) -> bool {
    !g.is_empty()
        && !Path::new(g).is_absolute()
        && !g.starts_with(['/', '\\'])
        && !g.contains(':')
        && !has_parent_dir(g)
        && !secretish(g)
        && !g.split(['/', '\\']).any(|c| c.starts_with('.') && c != ".")
        && !g.contains("{.")
}

/// Only these read-only git subcommands run without the phone. Every build/test/package runner
/// (cargo, npm, pytest, python, go, make, node ...) executes workspace code and is Sensitive.
const SAFE_BASH: &[&[&str]] = &[&["git", "status"], &["git", "diff"], &["git", "log"], &["git", "show"]];
const RUNNERS: &[&str] = &[
    "cargo", "rustc", "rustup", "npm", "npx", "pnpm", "yarn", "bun", "deno", "node", "pytest", "python", "python3", "py",
    "pip", "pip3", "uv", "poetry", "go", "make", "gmake", "cmake", "ninja", "gradle", "mvn", "dotnet", "java", "ruby",
    "bundle", "rake", "php", "composer", "tsc", "vitest", "jest", "bash", "sh", "pwsh", "powershell", "cmd",
];
const FORBIDDEN_BASH_CHARS: &[char] = &[';', '&', '|', '<', '>', '`', '$', '(', ')', '{', '}', '\n', '\r', '\\', '"', '\'', '*', '?', '~', '!', '#', '%'];
const FORBIDDEN_FLAGS: &[&str] = &["--output", "--config", "--exec", "--ext-diff", "--open-files-in-pager", "--manifest-path", "--target-dir", "-o", "-c", "-C"];

fn bash_class(cmd: &str, cwd: &Path, ws: &Path) -> Class {
    let l = cmd.to_ascii_lowercase();
    // Named so the phone sees why; the allowlist below is what actually decides.
    for (needle, why) in [
        ("git push", "git push"), ("publish", "publish"), ("deploy", "deploy"), ("curl", "network upload"),
        ("wget", "network upload"), ("scp ", "network upload"), ("rm ", "delete"), ("del ", "delete"),
        ("rmdir", "delete"), ("remove-item", "delete"), ("sudo", "privilege"),
    ] {
        if l.contains(needle) {
            return sens(why);
        }
    }
    if cmd.chars().any(|c| FORBIDDEN_BASH_CHARS.contains(&c)) {
        return sens("shell metacharacters");
    }
    let toks: Vec<&str> = cmd.split_whitespace().collect();
    if let Some(first) = toks.first() {
        let base = first.rsplit('/').next().unwrap_or(first).to_ascii_lowercase();
        let base = base.strip_suffix(".exe").unwrap_or(&base);
        if RUNNERS.contains(&base) {
            return sens("build/test/package runner: executes workspace code (build scripts, test hooks)");
        }
    }
    if !SAFE_BASH.iter().any(|p| toks.len() >= p.len() && toks[..p.len()] == **p) {
        return sens("command not on the read-only allowlist");
    }
    for t in &toks {
        let tl = t.to_ascii_lowercase();
        if FORBIDDEN_FLAGS.iter().any(|f| *t == *f || tl.starts_with(&format!("{f}="))) {
            return sens("flag can redirect output or config");
        }
        if secretish(t) {
            return sens("credential/secret-like argument");
        }
        // `--flag=<path>`: the value is a path too.
        let mut cands = vec![*t];
        if let Some((_, v)) = t.split_once('=') {
            cands.push(v);
        }
        for c in cands {
            if c.is_empty() {
                continue;
            }
            if Path::new(c).is_absolute() || c.starts_with(['/', '\\']) || c.contains(':') || has_parent_dir(c) || c.contains("..") {
                return sens("path argument absolute or escaping the workspace");
            }
            if c.contains('/') && path_class(c, cwd, ws, true) != Class::Safe {
                return sens("path argument outside the workspace");
            }
        }
    }
    Class::Safe
}

/// Plain worktree edits (not to config/build files), read-only git and in-workspace reads are
/// non-sensitive. Everything else, including every build/test runner and anything unknown, is sensitive.
pub fn classify(input: &HookInput, workspace: &Path) -> Class {
    let cwd = Path::new(&input.cwd);
    if path_class(".", cwd, workspace, false) != Class::Safe {
        return sens("cwd outside the workspace");
    }
    let s = |k: &str| input.tool_input.get(k).and_then(Value::as_str);
    match input.tool_name.as_str() {
        "Bash" => match s("command") {
            Some(c) if input.tool_input.get("run_in_background").and_then(Value::as_bool) != Some(true) => bash_class(c, cwd, workspace),
            _ => sens("missing or background command"),
        },
        "Write" | "Edit" | "MultiEdit" => match s("file_path") {
            Some(p) => path_class(p, cwd, workspace, true),
            None => sens("missing file_path"),
        },
        "NotebookEdit" => match s("notebook_path") {
            Some(p) => path_class(p, cwd, workspace, true),
            None => sens("missing notebook_path"),
        },
        "Read" => match s("file_path") {
            Some(p) => path_class(p, cwd, workspace, false),
            None => sens("missing file_path"),
        },
        "Grep" => {
            let p = match explicit_rel(s("path"), cwd, workspace) {
                Ok(p) => p,
                Err(c) => return c,
            };
            if !cwd.join(&p).is_file() {
                return sens("grep over a directory");
            }
            if input.tool_input.get("glob").is_some() && !s("glob").is_some_and(glob_ok) {
                return sens("glob reaches outside or at secrets");
            }
            Class::Safe
        }
        "Glob" | "LS" => {
            if let Err(c) = explicit_rel(s("path"), cwd, workspace) {
                return c;
            }
            if input.tool_name == "Glob" && !s("pattern").is_some_and(glob_ok) {
                return sens("pattern reaches outside or at secrets");
            }
            Class::Safe
        }
        "TodoWrite" => Class::Safe,
        n if n.starts_with("mcp__") => sens("MCP tool"),
        "WebFetch" | "WebSearch" => sens("network access"),
        _ => sens("unknown tool"),
    }
}

// ───────────── evidence ─────────────

fn redact(s: &str) -> String {
    let mut out = Vec::new();
    let mut hide_next = false;
    for tok in s.split(' ') {
        let l = tok.to_ascii_lowercase();
        let secret_value = hide_next
            || l.starts_with("sk-") || l.starts_with("ghp_") || l.starts_with("github_pat_") || l.starts_with("xox")
            || l.starts_with("akia") || l.starts_with("eyj") || l.starts_with("bearer");
        hide_next = l == "bearer" || l.ends_with("authorization:");
        if let Some((k, _)) = tok.split_once('=') {
            if secretish(k) || k.to_ascii_lowercase().contains("key") || k.to_ascii_lowercase().contains("pass") {
                out.push(format!("{k}=[redacted]"));
                continue;
            }
        }
        out.push(if secret_value { "[redacted]".into() } else { tok.to_string() });
    }
    out.join(" ")
}

fn misleading_char(c: char) -> bool {
    c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

const MAX_PREVIEW: usize = 6000;

/// The text the phone shows. It must be exactly the action: if redaction would alter the shown
/// input, or it is too long to show whole, or it hides characters, this returns Err and the
/// caller denies (a redacted/truncated preview is not what would run).
pub fn evidence_text(input: &HookInput, run: &str, class_reason: &str, hash: &str) -> Result<String> {
    let preview = serde_json::to_string_pretty(&input.tool_input)?;
    ensure!(preview.len() <= MAX_PREVIEW, "action too large to show on the phone in full; denied");
    ensure!(redact(&preview) == preview, "action contains secret-like text that cannot be shown unaltered; denied");
    ensure!(!preview.chars().any(|c| misleading_char(c) && c != '\n'), "action contains hidden/control characters; denied");
    ensure!(!run.chars().any(misleading_char) && !input.cwd.chars().any(misleading_char), "run/cwd contain hidden characters; denied");
    Ok(format!(
        "Away approval request\nRun: {run}\nTool: {}\nWorking directory: {}\nWhy it needs approval: {class_reason}\nAction hash: {hash}\nInput (exact, unredacted, complete; syncs to workspace peers until decided):\n{preview}\n",
        input.tool_name, input.cwd
    ))
}

// ───────────── gate flow ─────────────

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn lock_retry<'a>(store: &'a OrchestrationStore, until: Instant) -> Result<LocalGuard<'a>> {
    loop {
        match store.lock_local() {
            Ok(g) => return Ok(g),
            Err(e) if Instant::now() >= until => return Err(e),
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn workspace_id(dir: &Path) -> Result<String> {
    let path = dir.join(".sentfinder/workspace.json");
    let meta = std::fs::symlink_metadata(&path)?;
    ensure!(meta.is_file() && meta.len() <= 64 * 1024, "unsafe workspace.json");
    let v: Value = serde_json::from_slice(&std::fs::read(path)?)?;
    Ok(v.get("id").and_then(Value::as_str).context("workspace id")?.to_string())
}

fn decision_file(dir: &Path, request_id: &str, phone: &str) -> PathBuf {
    dir.join(format!(".sentfinder/gates/v1/decisions/{request_id}-{phone}.json"))
}

/// Register a ToolAction gate request and wait (bounded) for the paired phone's decision.
/// Returns `Ok(true)` only for a verified, consumed APPROVE bound to this exact action hash.
/// Any error, denial or timeout is not approval. This process is the sole consumer of its request.
pub fn gate_action(dir: &Path, run: &str, input: &HookInput, why: &str, wait: Duration, poll: Duration) -> Result<bool> {
    let start = Instant::now();
    let deadline = start + wait;
    let ws = workspace_id(dir)?;
    let store = OrchestrationStore::open(dir, &ws)?;
    let owner = crate::device_id(dir)?;
    let hash = action_hash(input);
    let text = evidence_text(input, run, why, &hash)?.into_bytes();
    let sha = store.write_evidence(&text)?;
    let result = gate_wait(dir, &store, &ws, &owner, &hash, &sha, text.len() as u64, wait, poll, start, deadline);
    // Evidence is synced to workspace peers and otherwise kept forever: remove it once decided or timed out.
    remove_evidence(dir, &sha);
    result
}

fn remove_evidence(dir: &Path, sha: &str) {
    if sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        let _ = std::fs::remove_file(dir.join(format!(".sentfinder/gate-evidence/v1/{sha}")));
    }
}

#[allow(clippy::too_many_arguments)]
fn gate_wait(
    dir: &Path, store: &OrchestrationStore, ws: &str, owner: &str, hash: &str, sha: &str, size: u64, wait: Duration,
    poll: Duration, start: Instant, deadline: Instant,
) -> Result<bool> {
    let ws = ws.to_string();
    let evidence = vec![EvidenceRef {
        id: "action".into(),
        media_type: "text/plain".into(),
        sha256: sha.to_string(),
        size,
        label: "Action requested by the agent".into(),
    }];
    let created = now_ms();
    let draft = |phone: String| -> Result<GateRequest> {
        Ok(GateRequest {
            version: 1,
            id: format!("gate_{}", uuid::Uuid::new_v4()),
            workspace_id: ws.clone(),
            owner_device_id: owner.to_string(),
            phone_device_id: phone,
            task_id: None,
            purpose: GatePurpose::ToolAction,
            action_sha256: hash.to_string(),
            evidence_sha256: evidence_manifest_hash(&evidence)?,
            evidence: evidence.clone(),
            created_ms: created,
            expires_ms: created + (wait.as_millis() as i64).clamp(1, 600_000),
            nonce: "placeholder".into(),
        })
    };
    let registered = {
        let guard = lock_retry(store, start + Duration::from_secs(5).min(wait))?;
        let trust: Value = guard.read(LocalRecord::PhoneTrust)?;
        let phone = trust.get("phone_device_id").and_then(Value::as_str).context("no paired phone")?.to_string();
        let r = sentfinder_net::gate_store::register_request(&guard, store, draft(phone)?)?;
        store.write_request(&r)?;
        r
    };
    let path = decision_file(dir, &registered.id, &registered.phone_device_id);
    while Instant::now() < deadline {
        if let Ok(meta) = std::fs::symlink_metadata(&path) {
            if meta.is_file() && meta.len() <= 64 * 1024 {
                if let Ok(decision) = serde_json::from_slice(&std::fs::read(&path)?) {
                    let guard = lock_retry(&store, deadline)?;
                    if let Ok(c) = sentfinder_net::gate_store::verify_and_consume(&guard, store, &decision, &registered, now_ms()) {
                        return Ok(c.approved());
                    }
                }
            }
        }
        std::thread::sleep(poll);
    }
    Ok(false)
}

// ───────────── process entry points ─────────────

fn read_stdin_bounded() -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    std::io::stdin().lock().take(MAX_STDIN + 1).read_to_end(&mut buf)?;
    ensure!(buf.len() as u64 <= MAX_STDIN, "hook input too large");
    Ok(buf)
}

fn inner(workspace: &Path, run: &str, wait: u64) -> Result<bool> {
    let input = parse_input(&read_stdin_bounded()?)?;
    match classify(&input, workspace) {
        Class::Safe => Ok(true),
        Class::Sensitive(why) => {
            eprintln!("sentfinder away: waiting for phone approval ({why})");
            gate_action(workspace, run, &input, &why, Duration::from_secs(wait), Duration::from_millis(1000))
        }
    }
}

/// Inner process: exit [`INNER_ALLOW`] to allow, anything else is deny.
pub fn inner_main(workspace: &Path, run: &str, wait: u64) -> i32 {
    match std::panic::catch_unwind(|| inner(workspace, run, wait)) {
        Ok(Ok(true)) => INNER_ALLOW,
        Ok(Ok(false)) => {
            eprintln!("sentfinder away: denied (not approved)");
            2
        }
        Ok(Err(e)) => {
            eprintln!("sentfinder away: denied ({e:#})");
            2
        }
        Err(_) => 2,
    }
}

fn outer(workspace: &Path, run: &str, wait: u64) -> Result<bool> {
    let exe = std::env::current_exe()?;
    let mut child = Command::new(exe)
        .args(["away-hook", "--inner", "--workspace"])
        .arg(workspace)
        .args(["--run", run, "--wait-secs", &wait.to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()?;
    let mut stdin = child.stdin.take().context("no child stdin")?;
    // May block forever if the caller never closes our stdin; the deadline below does not depend on it.
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if std::io::stdin().lock().take(MAX_STDIN + 1).read_to_end(&mut buf).is_ok() && buf.len() as u64 <= MAX_STDIN {
            let _ = stdin.write_all(&buf);
        }
    });
    let deadline = Instant::now() + Duration::from_secs(wait + 10);
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status.code() == Some(INNER_ALLOW));
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("hook deadline exceeded");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Outer process: the only exit codes it can produce are 0 (allow) and 2 (deny).
pub fn hook_main(workspace: &Path, run: &str, wait: u64) -> i32 {
    match std::panic::catch_unwind(|| outer(workspace, run, wait)) {
        Ok(Ok(true)) => 0,
        Ok(Ok(false)) => {
            eprintln!("sentfinder away: tool call denied");
            2
        }
        Ok(Err(e)) => {
            eprintln!("sentfinder away: tool call denied ({e:#})");
            2
        }
        Err(_) => {
            eprintln!("sentfinder away: tool call denied (internal error)");
            2
        }
    }
}

/// Supervisor pre-launch check on the exact hook executable: garbage input must exit 2 and a
/// plain in-workspace read must exit 0. Catches a missing/broken binary (which would fail open).
pub fn selftest(exe: &Path, workspace: &Path) -> Result<()> {
    let run = |stdin: &str| -> Result<Option<i32>> {
        let mut c = Command::new(exe)
            .args(["away-hook", "--workspace"])
            .arg(workspace)
            .args(["--run", "selftest", "--wait-secs", "2"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        c.stdin.take().context("stdin")?.write_all(stdin.as_bytes())?;
        Ok(c.wait()?.code())
    };
    ensure!(run("not json")? == Some(2), "hook selftest: garbage input did not exit 2");
    let ok = json!({"hook_event_name":"PreToolUse","tool_name":"Read","tool_input":{"file_path":"."},"cwd":workspace.to_string_lossy()});
    ensure!(run(&ok.to_string())? == Some(0), "hook selftest: in-workspace read was not allowed");
    Ok(())
}
