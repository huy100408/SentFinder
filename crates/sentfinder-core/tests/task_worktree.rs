use sentfinder_core::task_worktree::{git_executable, prepare, run_test, subject};
use std::{fs, path::Path, process::Command};

#[test]
fn oversized_output_is_stopped_while_child_is_running() {
    let r = repo();
    let root = tempfile::tempdir().unwrap();
    let w = prepare(r.path(), root.path(), "plan", "output", 1).unwrap();
    let exe = std::env::current_exe().unwrap();
    for fixture in ["output_fixture", "stderr_fixture"] {
        let start = std::time::Instant::now();
        let result = run_test(
            &w,
            exe.to_str().unwrap(),
            &["--exact", fixture, "--nocapture"],
        );
        assert!(result.is_err());
        assert!(
            start.elapsed() < std::time::Duration::from_secs(4),
            "oversized child was not stopped promptly"
        );
    }
}

#[test]
fn output_fixture() {
    if std::env::args().any(|a| a == "--nocapture") {
        use std::io::Write;
        std::io::stdout()
            .write_all(&vec![b'x'; 2 * 1024 * 1024])
            .unwrap();
        std::thread::sleep(std::time::Duration::from_secs(8));
    }
}

#[test]
fn stderr_fixture() {
    if std::env::args().any(|a| a == "--nocapture") {
        use std::io::Write;
        std::io::stderr()
            .write_all(&vec![b'x'; 2 * 1024 * 1024])
            .unwrap();
        std::thread::sleep(std::time::Duration::from_secs(8));
    }
}

#[test]
fn rejects_indexed_symlink_and_submodule() {
    for mode in ["120000", "160000"] {
        let r = repo();
        let root = tempfile::tempdir().unwrap();
        let oid = Command::new(git_executable())
            .args(["rev-parse", "HEAD"])
            .current_dir(r.path())
            .output()
            .unwrap();
        let oid = String::from_utf8(oid.stdout).unwrap();
        git(
            r.path(),
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                mode,
                oid.trim(),
                "escape",
            ],
        );
        git(r.path(), &["commit", "-qm", "unsafe fixture"]);
        let err = prepare(r.path(), root.path(), "plan", "task", 1).unwrap_err();
        assert!(
            err.to_string().contains("symlinks and submodules"),
            "{err:#}"
        );
    }
}

#[cfg(unix)]
#[test]
fn refuses_tracked_parent_replaced_by_symlink() {
    use std::os::unix::fs::symlink;
    let r = repo();
    let root = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    fs::create_dir(r.path().join("dir")).unwrap();
    fs::write(r.path().join("dir/file"), "base").unwrap();
    git(r.path(), &["add", "dir/file"]);
    git(r.path(), &["commit", "-qm", "directory"]);
    let w = prepare(r.path(), root.path(), "plan", "task", 1).unwrap();
    fs::write(external.path().join("file"), "base").unwrap();
    fs::remove_dir_all(w.path.join("dir")).unwrap();
    symlink(external.path(), w.path.join("dir")).unwrap();
    assert!(subject(&w).is_err());
}

fn git(dir: &Path, args: &[&str]) {
    assert!(Command::new(git_executable())
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap()
        .success());
}
fn repo() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    git(t.path(), &["init", "-q"]);
    git(t.path(), &["config", "user.name", "Fixture"]);
    git(
        t.path(),
        &["config", "user.email", "fixture@example.invalid"],
    );
    fs::write(t.path().join("tracked"), "base\n").unwrap();
    git(t.path(), &["add", "tracked"]);
    git(t.path(), &["commit", "-qm", "fixture"]);
    t
}
#[test]
fn creates_isolated_worktree_and_runs_real_test() {
    let r = repo();
    let root = tempfile::tempdir().unwrap();
    let w = prepare(r.path(), root.path(), "plan-1", "task-1", 1).unwrap();
    assert_ne!(w.path, r.path());
    let before = subject(&w).unwrap();
    let git_path = git_executable();
    let result = run_test(&w, git_path.to_str().unwrap(), &["status", "--porcelain"]).unwrap();
    assert!(result.success);
    assert_eq!(result.subject_sha256, before);
    fs::write(w.path.join("tracked"), "changed\n").unwrap();
    assert_ne!(subject(&w).unwrap(), before);
    assert_eq!(
        fs::read_to_string(r.path().join("tracked")).unwrap(),
        "base\n"
    );
}

#[test]
fn rejects_dirty_base_escape_duplicates_and_untracked() {
    let r = repo();
    let root = tempfile::tempdir().unwrap();
    assert!(prepare(r.path(), root.path(), "../bad", "task", 1).is_err());
    assert!(prepare(r.path(), r.path(), "plan", "task", 1).is_err());
    fs::write(r.path().join("tracked"), "dirty").unwrap();
    assert!(prepare(r.path(), root.path(), "plan", "task", 1).is_err());
    fs::write(r.path().join("tracked"), "base\n").unwrap();
    let w = prepare(r.path(), root.path(), "plan", "task", 1).unwrap();
    assert!(prepare(r.path(), root.path(), "plan", "task", 1).is_err());
    fs::write(w.path.join("new"), "untracked").unwrap();
    assert!(subject(&w).is_err());
}

#[test]
fn failure_is_real_and_not_a_pass() {
    let r = repo();
    let root = tempfile::tempdir().unwrap();
    let w = prepare(r.path(), root.path(), "plan", "task", 1).unwrap();
    let git_path = git_executable();
    let evidence = run_test(
        &w,
        git_path.to_str().unwrap(),
        &["rev-parse", "--verify", "missing-ref"],
    )
    .unwrap();
    assert!(!evidence.success);
    assert_ne!(evidence.exit_code, Some(0));
    assert_eq!(evidence.subject_sha256, subject(&w).unwrap());
}
