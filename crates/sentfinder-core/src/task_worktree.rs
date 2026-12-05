//! Local Git primitives only. These are not an authorization boundary or an OS sandbox.
//! Callers must authorize each subprocess and keep all paths and output local.
use anyhow::{bail, ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

const LIMIT: usize = 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Worktree {
    pub path: PathBuf,
    pub base_commit: String,
    pub branch: String,
}
#[derive(Debug)]
pub struct TestEvidence {
    pub subject_sha256: String,
    pub executable: String,
    pub args: Vec<String>,
    pub success: bool,
    pub exit_code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Resolve Git for all worktree operations without changing process-wide environment.
pub fn git_executable() -> PathBuf {
    #[cfg(windows)]
    if let Some(program_files) = std::env::var_os("ProgramFiles") {
        let git = PathBuf::from(program_files).join("Git/cmd/git.exe");
        if git.is_file() {
            return git;
        }
    }
    PathBuf::from("git")
}

// Drain both pipes concurrently and kill the direct child on excess or read failure.
// Descendants are not contained by this primitive.
fn bounded_output(command: &mut Command) -> Result<Output> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let (tx, rx) = mpsc::channel();
    for (index, mut pipe) in [
        (
            0,
            Box::new(child.stdout.take().context("missing stdout")?) as Box<dyn Read + Send>,
        ),
        (
            1,
            Box::new(child.stderr.take().context("missing stderr")?) as Box<dyn Read + Send>,
        ),
    ] {
        let tx = tx.clone();
        thread::spawn(move || {
            let mut bytes = Vec::new();
            let result = pipe
                .by_ref()
                .take(LIMIT as u64 + 1)
                .read_to_end(&mut bytes)
                .map(|_| bytes);
            let _ = tx.send((index, result));
        });
    }
    drop(tx);
    let mut streams = [None, None];
    while streams.iter().any(Option::is_none) {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok((index, Ok(bytes))) if bytes.len() <= LIMIT => streams[index] = Some(bytes),
            Ok((_, Ok(_))) => {
                let _ = child.kill();
                let _ = child.wait();
                bail!("subprocess output too large");
            }
            Ok((_, Err(err))) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(err.into());
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let _ = child.kill();
                let _ = child.wait();
                bail!("subprocess output reader failed");
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    let status = child.wait()?;
    Ok(Output {
        status,
        stdout: streams[0].take().unwrap(),
        stderr: streams[1].take().unwrap(),
    })
}

fn git(dir: &Path, args: &[&str]) -> Result<Output> {
    let output = bounded_output(Command::new(git_executable()).args(args).current_dir(dir))?;
    ensure!(
        output.status.success(),
        "git failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    ensure!(output.stdout.len() <= LIMIT, "git output too large");
    Ok(output)
}
fn text(output: Output) -> Result<String> {
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 80
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}
fn check_files(path: &Path) -> Result<()> {
    let entries = git(path, &["ls-files", "--stage", "-z"])?;
    for entry in entries.stdout.split(|b| *b == 0).filter(|x| !x.is_empty()) {
        let tab = entry
            .iter()
            .position(|x| *x == b'\t')
            .context("invalid index")?;
        let mode = &entry[..6.min(tab)];
        ensure!(
            mode != b"120000" && mode != b"160000",
            "symlinks and submodules are not supported"
        );
        let name = std::str::from_utf8(&entry[tab + 1..]).context("non UTF-8 tracked path")?;
        let mut current = path.to_path_buf();
        for component in name.split('/') {
            ensure!(
                !component.is_empty()
                    && component != "."
                    && component != ".."
                    && !component.contains('\\'),
                "invalid tracked path"
            );
            current.push(component);
            match fs::symlink_metadata(&current) {
                Ok(metadata) => {
                    ensure!(
                        !metadata.file_type().is_symlink(),
                        "symlink in tracked path"
                    );
                    #[cfg(windows)]
                    {
                        use std::os::windows::fs::MetadataExt;
                        ensure!(
                            metadata.file_attributes() & 0x400 == 0,
                            "reparse point in tracked path"
                        );
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
                Err(error) => return Err(error.into()),
            }
        }
    }
    // Refuse all untracked files, including ignored files: they cannot be omitted from evidence.
    let untracked = git(path, &["ls-files", "--others", "-z"])?;
    ensure!(
        untracked.stdout.is_empty(),
        "untracked files cannot be represented safely"
    );
    Ok(())
}

/// Create an isolated branch and worktree under an existing, user-selected directory.
pub fn prepare(repo: &Path, root: &Path, plan: &str, task: &str, attempt: u32) -> Result<Worktree> {
    ensure!(
        valid_id(plan) && valid_id(task) && attempt > 0,
        "invalid task identifiers"
    );
    let repo = fs::canonicalize(repo)?;
    let root = fs::canonicalize(root)?;
    ensure!(
        !root.starts_with(&repo) && !repo.starts_with(&root),
        "worktree root must be outside the repository"
    );
    #[cfg(windows)]
    let root = {
        let root_str = root.to_str().context("non UTF-8 path")?;
        if let Some(path) = root_str.strip_prefix(r"\\?\UNC\") {
            PathBuf::from(format!(r"\\{path}"))
        } else if let Some(path) = root_str.strip_prefix(r"\\?\") {
            PathBuf::from(path)
        } else {
            root
        }
    };
    let top = fs::canonicalize(text(git(&repo, &["rev-parse", "--show-toplevel"])?)?)?;
    ensure!(repo == top, "repository root required");
    check_files(&repo)?;
    ensure!(
        git(&repo, &["status", "--porcelain", "--untracked-files=all"])?
            .stdout
            .is_empty(),
        "dirty base refused"
    );
    let base_commit = text(git(&repo, &["rev-parse", "HEAD"])?)?;
    let branch = format!("sf/{plan}/{task}/{attempt}");
    let path = root.join(format!("{plan}-{task}-{attempt}"));
    ensure!(
        !path.exists() && fs::symlink_metadata(&path).is_err(),
        "destination already exists"
    );
    let path_arg = path.to_str().context("non UTF-8 path")?;
    git(
        &repo,
        &["worktree", "add", "-b", &branch, path_arg, &base_commit],
    )?;
    Ok(Worktree {
        path,
        base_commit,
        branch,
    })
}

/// Hash the current HEAD and complete tracked binary diff; unsupported/untracked data blocks.
pub fn subject(worktree: &Worktree) -> Result<String> {
    check_files(&worktree.path)?;
    let head = git(&worktree.path, &["rev-parse", "HEAD"])?;
    // Check both index and working tree, relative to HEAD.
    // Bind index and worktree separately so staged and unstaged changes cannot cancel.
    let staged = git(
        &worktree.path,
        &[
            "diff",
            "--cached",
            "--binary",
            "--no-ext-diff",
            "HEAD",
            "--",
        ],
    )?;
    let unstaged = git(&worktree.path, &["diff", "--binary", "--no-ext-diff", "--"])?;
    let diff = [staged.stdout, unstaged.stdout].concat();
    // Detect tracked paths replaced with symlinks; Git normally reports a type change.
    let types = git(
        &worktree.path,
        &["diff", "--name-only", "--diff-filter=T", "HEAD", "--"],
    )?;
    ensure!(
        types.stdout.is_empty(),
        "file type changes are not supported"
    );
    let mut hash = Sha256::new();
    hash.update(b"sentfinder-task-subject-v1\0");
    hash.update((head.stdout.len() as u64).to_be_bytes());
    hash.update(head.stdout);
    hash.update((diff.len() as u64).to_be_bytes());
    hash.update(diff);
    Ok(hex::encode(hash.finalize()))
}

/// Environment variables a test child may inherit. Everything else (tokens, API keys, cloud
/// credentials) is dropped.
const ENV_ALLOW: &[&str] = &["PATH", "SYSTEMROOT", "TEMP", "TMP", "HOME", "USERPROFILE", "LANG", "PATHEXT", "COMSPEC"];

/// Clear the command's environment and re-add only the allow-listed, non-secret variables.
pub fn scrub_env(command: &mut Command) -> &mut Command {
    command.env_clear();
    for (k, v) in std::env::vars_os() {
        if k.to_str().is_some_and(|k| ENV_ALLOW.iter().any(|a| a.eq_ignore_ascii_case(k))) {
            command.env(k, v);
        }
    }
    command
}

/// Run an already-authorized executable directly, with argument boundaries preserved.
/// This does not authorize the command, sanitize output, or establish reviewer identity.
pub fn run_test(worktree: &Worktree, executable: &str, args: &[&str]) -> Result<TestEvidence> {
    ensure!(!executable.is_empty(), "missing executable");
    let before = subject(worktree)?;
    let mut command = Command::new(executable);
    command.args(args).current_dir(&worktree.path);
    scrub_env(&mut command);
    let output = bounded_output(&mut command)?;
    let after = subject(worktree)?;
    if before != after {
        bail!("test changed the subject; evidence is stale");
    }
    Ok(TestEvidence {
        subject_sha256: before,
        executable: executable.to_owned(),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        success: output.status.success(),
        exit_code: output.status.code(),
        stdout: output.stdout,
        stderr: output.stderr,
    })
}
