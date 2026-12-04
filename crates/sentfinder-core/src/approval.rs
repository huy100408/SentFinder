use std::path::Path;

use crate::model::{ActionKind, GatedAction};
use crate::util::normalize_joined;

/// Whether `action` requires a human approval gate.
/// FileWrite/FileDelete require approval if any path (resolved against `workspace_root`,
/// lexical normalize, no filesystem access) is outside `<root>/.sentfinder`.
pub fn requires_approval(action: &GatedAction, workspace_root: &Path) -> bool {
    match action.kind {
        ActionKind::ShellCommand | ActionKind::PackageInstall => true,
        ActionKind::Message => false,
        ActionKind::FileWrite | ActionKind::FileDelete => {
            let gate = workspace_root.join(".sentfinder");
            let gate_n = normalize_joined(workspace_root, gate.to_str().unwrap_or(".sentfinder"));
            action.paths.iter().any(|p| {
                let n = normalize_joined(workspace_root, p);
                !path_is_within(&n, &gate_n)
            })
        }
    }
}

fn path_is_within(path: &Path, dir: &Path) -> bool {
    let mut cur = Some(path);
    while let Some(p) = cur {
        if p == dir {
            return true;
        }
        cur = p.parent();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn action(kind: ActionKind, paths: &[&str]) -> GatedAction {
        GatedAction {
            kind,
            command: None,
            paths: paths.iter().map(|s| s.to_string()).collect(),
            description: "d".into(),
        }
    }

    #[test]
    fn shell_and_pkg_always() {
        let root = PathBuf::from("/tmp/ws");
        assert!(requires_approval(
            &action(ActionKind::ShellCommand, &[]),
            &root
        ));
        assert!(requires_approval(
            &action(ActionKind::PackageInstall, &[]),
            &root
        ));
        assert!(!requires_approval(&action(ActionKind::Message, &[]), &root));
    }

    #[test]
    fn file_write_inside_sentfinder_ok() {
        let root = PathBuf::from("/tmp/ws");
        assert!(!requires_approval(
            &action(ActionKind::FileWrite, &[".sentfinder/reports/a.md"]),
            &root
        ));
        assert!(requires_approval(
            &action(ActionKind::FileDelete, &["src/main.rs"]),
            &root
        ));
        assert!(requires_approval(
            &action(ActionKind::FileWrite, &[".sentfinder/../secrets.env"]),
            &root
        ));
    }
}
