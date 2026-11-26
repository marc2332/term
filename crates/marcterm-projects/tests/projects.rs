use marcterm_projects::{detect_project, list_worktrees};

#[test]
fn untracked_files_are_counted_before_the_first_commit() {
    let directory = tempfile::tempdir().unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q", "-b", "main"])
            .arg(directory.path())
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(directory.path().join("new.txt"), "first\nsecond\n").unwrap();
    for _ in 0..8 {
        let worktrees = futures::executor::block_on(list_worktrees(
            directory.path().to_path_buf(),
            Vec::new(),
            false,
        ))
        .unwrap();
        assert_eq!(
            worktrees[0].diff,
            Some(marcterm_projects::DiffStats {
                added: 2,
                removed: 0,
            })
        );
    }
}

#[test]
fn resolves_server_project_paths_and_lists_the_main_worktree() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("project");
    let trunk = root.join("trunk");
    std::fs::create_dir_all(&trunk).unwrap();
    let status = std::process::Command::new("git")
        .args(["init", "-q", "-b", "main"])
        .arg(&trunk)
        .status()
        .unwrap();
    assert!(status.success());
    let project = detect_project(&root).unwrap();
    assert_eq!(project.main, trunk);
    assert_eq!(project.root, root);
    let worktrees =
        futures::executor::block_on(list_worktrees(project.main, Vec::new(), false)).unwrap();
    assert_eq!(worktrees.len(), 1);
    assert!(worktrees[0].is_main);
    assert_eq!(worktrees[0].path, trunk);
}

#[test]
fn archived_worktrees_are_listed_without_computing_their_diffs() {
    let directory = tempfile::tempdir().unwrap();
    let main = directory.path().join("trunk");
    let archived = directory.path().join("archived");
    std::fs::create_dir_all(&main).unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q", "-b", "main"])
            .arg(&main)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        std::process::Command::new("git")
            .arg("-C")
            .arg(&main)
            .args(["worktree", "add", "--orphan", "-b", "archived"])
            .arg(&archived)
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(archived.join("untracked.txt"), "hidden diff\n").unwrap();
    let worktrees =
        futures::executor::block_on(list_worktrees(main, vec!["archived".into()], false)).unwrap();
    assert_eq!(worktrees.len(), 2);
    let hidden = worktrees
        .iter()
        .find(|worktree| worktree.name == "archived")
        .unwrap();
    assert_eq!(hidden.diff, None);
    assert_eq!(hidden.pull_request, None);
    assert!(
        worktrees
            .iter()
            .find(|worktree| worktree.is_main)
            .unwrap()
            .diff
            .is_some()
    );
}
