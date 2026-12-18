//! Isolated Git CLI fixtures are used only as an independent oracle. The reader itself is pure
//! Rust and never starts a git process, writes repository files or runs hooks.

use std::collections::BTreeSet;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

use super::*;
use crate::repo::GitChangeKind::{Added, Deleted, Modified};

type TestResult = Result<(), Box<dyn Error>>;

struct Fixture {
    _tmp: TempDir,
    root: PathBuf,
    home: PathBuf,
}

impl Fixture {
    fn new() -> Result<Self, Box<dyn Error>> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("work");
        let home = tmp.path().join("home");
        fs::create_dir_all(&root)?;
        fs::create_dir_all(&home)?;
        Ok(Self {
            _tmp: tmp,
            root,
            home,
        })
    }

    fn git(&self, args: &[&str]) -> Result<String, Box<dyn Error>> {
        let output = Command::new("git")
            .current_dir(&self.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.home.join("gitconfig"))
            .env("HOME", &self.home)
            .env("GIT_AUTHOR_NAME", "Folio Test")
            .env("GIT_AUTHOR_EMAIL", "folio@example.invalid")
            .env("GIT_COMMITTER_NAME", "Folio Test")
            .env("GIT_COMMITTER_EMAIL", "folio@example.invalid")
            .args(args)
            .output()?;
        if !output.status.success() {
            return Err(format!(
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&output.stderr)
            )
            .into());
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    fn init(&self) -> Result<(), Box<dyn Error>> {
        self.git(&["init", "-q", "-b", "main", "."])?;
        self.git(&["config", "core.autocrlf", "false"])?;
        self.git(&["config", "core.quotepath", "false"])?;
        Ok(())
    }
}

fn git_available() -> bool {
    Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

fn write(root: &Path, rel: &str, content: &str) -> Result<(), Box<dyn Error>> {
    let path = root.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, content)?;
    Ok(())
}

fn read(root: &Path, rel: &str) -> Result<String, Box<dyn Error>> {
    Ok(fs::read_to_string(root.join(rel))?)
}

#[test]
fn reads_head_graph_status_and_never_writes_index_or_head() -> TestResult {
    if !git_available() {
        return Ok(());
    }
    let fx = Fixture::new()?;
    fx.init()?;
    write(&fx.root, "a.txt", "one")?;
    write(&fx.root, "b.txt", "two")?;
    fx.git(&["add", "-A"])?;
    fx.git(&["commit", "-qm", "first commit"])?;
    let first = fx.git(&["rev-parse", "HEAD"])?;

    write(&fx.root, "a.txt", "changed")?;
    fx.git(&["add", "a.txt"])?;
    write(&fx.root, "a.txt", "changed again")?;
    write(&fx.root, "staged.txt", "staged")?;
    fx.git(&["add", "staged.txt"])?;
    write(&fx.root, "untracked.txt", "not yet added")?;
    fs::remove_file(fx.root.join("b.txt"))?;

    let index_before = fs::read(fx.root.join(".git").join("index"))?;
    let head_before = fs::read(fx.root.join(".git").join("HEAD"))?;
    let mut repo = Repository::discover(&fx.root)?;
    let head = repo.head()?;
    assert_eq!(head.reference.as_deref(), Some("refs/heads/main"));
    assert_eq!(head.branch.as_deref(), Some("main"));
    assert_eq!(head.oid.as_deref(), Some(first.as_str()));

    let graph = repo.graph(10)?;
    assert_eq!(graph.commits.len(), 1);
    assert_eq!(graph.commits[0].id, first);
    assert_eq!(graph.commits[0].summary, "first commit");
    assert!(graph
        .references
        .iter()
        .any(|git_ref| git_ref.name == "refs/heads/main"));
    assert_eq!(graph.head.oid.as_deref(), Some(first.as_str()));

    let status = repo.status()?;
    assert_eq!(status.index_version, 2);
    assert_eq!(status.conflicted, Vec::<String>::new());
    assert_eq!(
        status
            .staged
            .iter()
            .map(|change| (change.path.as_str(), change.kind))
            .collect::<Vec<_>>(),
        vec![("a.txt", Modified), ("staged.txt", Added)]
    );
    assert_eq!(
        status
            .unstaged
            .iter()
            .map(|change| (change.path.as_str(), change.kind))
            .collect::<Vec<_>>(),
        vec![("a.txt", Modified), ("b.txt", Deleted)]
    );
    assert_eq!(status.untracked, vec!["untracked.txt".to_string()]);
    assert_eq!(fs::read(fx.root.join(".git").join("index"))?, index_before);
    assert_eq!(fs::read(fx.root.join(".git").join("HEAD"))?, head_before);
    Ok(())
}

#[test]
fn reads_packed_delta_objects_merge_graph_and_tree_diff() -> TestResult {
    if !git_available() {
        return Ok(());
    }
    let fx = Fixture::new()?;
    fx.init()?;
    write(&fx.root, "a.txt", "one line\n")?;
    write(&fx.root, "b.txt", "two\n")?;
    fx.git(&["add", "-A"])?;
    fx.git(&["commit", "-qm", "first"])?;
    let first = fx.git(&["rev-parse", "HEAD"])?;

    write(&fx.root, "a.txt", "one line changed\n")?;
    write(&fx.root, "c.txt", "three\n")?;
    fx.git(&["add", "-A"])?;
    fx.git(&["commit", "-qm", "second on main"])?;
    let main_second = fx.git(&["rev-parse", "HEAD"])?;

    fx.git(&["branch", "feature", &first])?;
    fx.git(&["switch", "-q", "feature"])?;
    write(&fx.root, "feature.txt", "feature only\n")?;
    fx.git(&["add", "-A"])?;
    fx.git(&["commit", "-qm", "feature work"])?;
    let feature_commit = fx.git(&["rev-parse", "HEAD"])?;

    fx.git(&["switch", "-q", "main"])?;
    write(&fx.root, "main.txt", "main only\n")?;
    fx.git(&["add", "-A"])?;
    fx.git(&["commit", "-qm", "more main work"])?;
    let main_third = fx.git(&["rev-parse", "HEAD"])?;
    fx.git(&[
        "merge",
        "--no-ff",
        "--no-edit",
        "-m",
        "merge feature",
        "feature",
    ])?;
    let merge_commit = fx.git(&["rev-parse", "HEAD"])?;
    assert_ne!(merge_commit, main_third);
    assert_ne!(merge_commit, feature_commit);

    // Force packed objects and likely OFS_DELTA entries, then verify the reader against them.
    fx.git(&["gc", "--aggressive", "--prune=now"])?;
    let mut repo = Repository::discover(&fx.root)?;
    let head = repo.head()?;
    assert_eq!(head.oid.as_deref(), Some(merge_commit.as_str()));
    let graph = repo.graph(20)?;
    assert!(
        graph.commits.len() >= 5,
        "merge plus both parents and ancestors"
    );
    let merge = graph
        .commits
        .iter()
        .find(|commit| commit.id == merge_commit)
        .ok_or("merge commit missing from graph")?;
    assert_eq!(merge.parents.len(), 2);
    assert!(merge.parents.contains(&main_third));
    assert!(merge.parents.contains(&feature_commit));
    assert_eq!(merge.summary, "merge feature");
    assert!(graph
        .references
        .iter()
        .any(|git_ref| git_ref.name == "refs/heads/feature"));

    let changes = repo.diff_commits(&first, &main_second)?;
    assert_eq!(
        changes
            .iter()
            .map(|change| (change.path.as_str(), change.kind))
            .collect::<Vec<_>>(),
        vec![("a.txt", Modified), ("c.txt", Added)]
    );
    let merged = repo.diff_commits(&first, &merge_commit)?;
    assert!(merged
        .iter()
        .any(|change| change.path == "feature.txt" && change.kind == Added));
    assert!(merged
        .iter()
        .any(|change| change.path == "main.txt" && change.kind == Added));

    let status = repo.status()?;
    assert_eq!(status.staged, Vec::new());
    assert_eq!(status.unstaged, Vec::new());
    assert_eq!(status.untracked, Vec::<String>::new());
    Ok(())
}

#[test]
fn non_repository_is_rejected_and_bare_repository_has_no_working_tree_status() -> TestResult {
    let tmp = tempfile::tempdir()?;
    assert!(matches!(
        Repository::discover(tmp.path()),
        Err(GitError::NotRepository(_))
    ));
    if git_available() {
        let bare = tmp.path().join("bare.git");
        let output = Command::new("git")
            .current_dir(tmp.path())
            .args(["init", "--bare", "-q", "bare.git"])
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", tmp.path().join("gitconfig"))
            .output()?;
        assert!(output.status.success());
        let mut repo = Repository::discover(&bare)?;
        assert!(repo.work_tree().is_none());
        assert!(matches!(repo.status(), Err(GitError::Unsupported(_))));
        let graph = repo.graph(10)?;
        assert!(graph.commits.is_empty());
    }
    Ok(())
}

#[test]
fn stages_unstages_and_commits_with_locks_and_git_cli_oracle() -> TestResult {
    if !git_available() {
        return Ok(());
    }
    let fx = Fixture::new()?;
    fx.init()?;
    write(&fx.root, "a.txt", "one")?;
    write(&fx.root, "b.txt", "two")?;
    fx.git(&["add", "-A"])?;
    fx.git(&["commit", "-qm", "first"])?;
    let first = fx.git(&["rev-parse", "HEAD"])?;
    let head_before = fs::read(fx.root.join(".git").join("HEAD"))?;

    write(&fx.root, "a.txt", "one updated")?;
    write(&fx.root, "added.txt", "brand new")?;
    fs::remove_file(fx.root.join("b.txt"))?;
    let mut repo = Repository::discover(&fx.root)?;
    let staged = repo.stage_paths(&["a.txt".into(), "added.txt".into(), "b.txt".into()])?;
    assert_eq!(staged.paths.len(), 3);
    assert!(!fx.root.join(".git").join("index.lock").exists());
    assert_eq!(
        fs::read(fx.root.join(".git").join("HEAD"))?,
        head_before,
        "staging must not move HEAD"
    );
    let status = repo.status()?;
    assert_eq!(
        status
            .staged
            .iter()
            .map(|change| (change.path.as_str(), change.kind))
            .collect::<Vec<_>>(),
        vec![
            ("a.txt", Modified),
            ("added.txt", Added),
            ("b.txt", Deleted)
        ]
    );
    assert_eq!(status.unstaged, Vec::new());
    assert_eq!(status.untracked, Vec::<String>::new());
    let git_staged = fx.git(&["diff", "--cached", "--name-status", "--no-renames"])?;
    assert_eq!(
        git_staged.lines().collect::<Vec<_>>(),
        vec!["M\ta.txt", "A\tadded.txt", "D\tb.txt"]
    );

    let unstaged = repo.unstage_paths(&["added.txt".into()])?;
    assert_eq!(unstaged.paths, vec!["added.txt".to_string()]);
    let status = repo.status()?;
    assert_eq!(
        status
            .staged
            .iter()
            .map(|change| change.path.as_str())
            .collect::<Vec<_>>(),
        vec!["a.txt", "b.txt"]
    );
    assert_eq!(status.untracked, vec!["added.txt".to_string()]);
    let git_staged = fx.git(&["diff", "--cached", "--name-status", "--no-renames"])?;
    assert!(!git_staged.contains("added.txt"));

    repo.stage_paths(&["added.txt".into()])?;
    let identity = GitIdentity {
        name: "Native Writer".into(),
        email: "native@example.invalid".into(),
    };
    let committed = repo.commit("commit from native writer\n\nbody line", &identity)?;
    assert_eq!(committed.commit, fx.git(&["rev-parse", "HEAD"])?);
    assert_eq!(fx.git(&["log", "-1", "--format=%P"])?, first);
    assert_eq!(
        fx.git(&["log", "-1", "--format=%s"])?,
        "commit from native writer"
    );
    assert_eq!(fx.git(&["cat-file", "-t", &committed.commit])?, "commit");
    let status = repo.status()?;
    assert_eq!(status.staged, Vec::new());
    assert_eq!(status.unstaged, Vec::new());
    assert_eq!(status.untracked, Vec::<String>::new());
    fx.git(&["fsck", "--strict", "--no-progress"])?;
    assert_eq!(
        fs::read(fx.root.join(".git").join("HEAD"))?,
        head_before,
        "committing a branch keeps HEAD symbolic"
    );
    assert!(
        fs::read(fx.root.join(".git").join("refs").join("heads").join("main"))?
            .starts_with(committed.commit.as_bytes())
    );
    Ok(())
}

#[test]
fn write_failures_preserve_foreign_locks_index_and_branch_ref() -> TestResult {
    if !git_available() {
        return Ok(());
    }
    let fx = Fixture::new()?;
    fx.init()?;
    write(&fx.root, "a.txt", "one")?;
    fx.git(&["add", "-A"])?;
    fx.git(&["commit", "-qm", "first"])?;
    let index_before = fs::read(fx.root.join(".git").join("index"))?;
    let ref_before = fs::read(fx.root.join(".git").join("refs").join("heads").join("main"))?;
    write(&fx.root, "a.txt", "changed")?;

    let mut repo = Repository::discover(&fx.root)?;
    let index_lock = fx.root.join(".git").join("index.lock");
    fs::write(&index_lock, b"foreign lock")?;
    assert!(repo.stage_paths(&["a.txt".into()]).is_err());
    assert_eq!(fs::read(&index_lock)?, b"foreign lock");
    assert_eq!(fs::read(fx.root.join(".git").join("index"))?, index_before);
    fs::remove_file(&index_lock)?;

    assert!(repo.stage_paths(&["../outside.txt".into()]).is_err());
    assert!(!index_lock.exists());
    assert_eq!(fs::read(fx.root.join(".git").join("index"))?, index_before);
    fs::create_dir(fx.root.join("folder"))?;
    write(&fx.root, "folder/inside.txt", "inside")?;
    assert!(repo.stage_paths(&["folder".into()]).is_err());
    assert!(!index_lock.exists());
    assert_eq!(fs::read(fx.root.join(".git").join("index"))?, index_before);

    let identity = GitIdentity {
        name: "Native Writer".into(),
        email: "native@example.invalid".into(),
    };
    assert!(repo.commit("nothing staged", &identity).is_err());
    assert_eq!(
        fs::read(fx.root.join(".git").join("refs").join("heads").join("main"))?,
        ref_before
    );

    repo.stage_paths(&["a.txt".into()])?;
    let ref_lock = fx
        .root
        .join(".git")
        .join("refs")
        .join("heads")
        .join("main.lock");
    fs::write(&ref_lock, b"foreign ref lock")?;
    assert!(repo.commit("blocked ref", &identity).is_err());
    assert_eq!(fs::read(&ref_lock)?, b"foreign ref lock");
    assert_eq!(
        fs::read(fx.root.join(".git").join("refs").join("heads").join("main"))?,
        ref_before
    );
    fs::remove_file(&ref_lock)?;
    let committed = repo.commit("second", &identity)?;
    assert_eq!(committed.reference, "refs/heads/main");
    assert_eq!(fx.git(&["rev-parse", "HEAD"])?, committed.commit);
    Ok(())
}

#[test]
fn creates_branch_ref_without_switching_or_touching_index_and_worktree() -> TestResult {
    if !git_available() {
        return Ok(());
    }
    let fx = Fixture::new()?;
    fx.init()?;
    write(&fx.root, "a.txt", "first state")?;
    fx.git(&["add", "-A"])?;
    fx.git(&["commit", "-qm", "first"])?;
    let first = fx.git(&["rev-parse", "HEAD"])?;
    write(&fx.root, "a.txt", "second state")?;
    fx.git(&["add", "-A"])?;
    fx.git(&["commit", "-qm", "second"])?;
    let second = fx.git(&["rev-parse", "HEAD"])?;
    let index_before = fs::read(fx.root.join(".git").join("index"))?;
    let head_before = fs::read(fx.root.join(".git").join("HEAD"))?;
    let mut repo = Repository::discover(&fx.root)?;

    let branch = repo.create_branch("feature/native-reader", &first)?;
    assert_eq!(branch.name, "feature/native-reader");
    assert_eq!(branch.reference, "refs/heads/feature/native-reader");
    assert_eq!(branch.oid, first);
    assert_eq!(
        fx.git(&["rev-parse", "refs/heads/feature/native-reader"])?,
        first
    );
    assert_eq!(
        repo.head()?.branch.as_deref(),
        Some("main"),
        "creating a branch must not switch HEAD"
    );
    assert_eq!(fs::read(fx.root.join(".git").join("index"))?, index_before);
    assert_eq!(fs::read(fx.root.join(".git").join("HEAD"))?, head_before);
    assert_eq!(read(&fx.root, "a.txt")?, "second state");
    assert!(repo
        .references()?
        .iter()
        .any(|git_ref| git_ref.name == "refs/heads/feature/native-reader"));

    assert!(repo
        .create_branch("feature/native-reader", &second)
        .is_err());
    assert_eq!(
        fx.git(&["rev-parse", "refs/heads/feature/native-reader"])?,
        first
    );
    for invalid in [
        "",
        "bad name",
        "bad..name",
        "bad/../name",
        "bad.lock",
        "-leading-dash",
        "bad@{name",
        "trailing.",
    ] {
        assert!(
            repo.create_branch(invalid, &second).is_err(),
            "branch name {invalid:?} must be rejected"
        );
    }

    let foreign_lock = fx
        .root
        .join(".git")
        .join("refs")
        .join("heads")
        .join("other.lock");
    fs::write(&foreign_lock, b"foreign lock")?;
    assert!(repo.create_branch("other", &second).is_err());
    assert_eq!(fs::read(&foreign_lock)?, b"foreign lock");
    assert!(!fx
        .root
        .join(".git")
        .join("refs")
        .join("heads")
        .join("other")
        .exists());
    fs::remove_file(&foreign_lock)?;
    let other = repo.create_branch("other", &second)?;
    assert_eq!(other.oid, second);
    assert_eq!(fx.git(&["rev-parse", "refs/heads/other"])?, second);
    assert_eq!(fs::read(fx.root.join(".git").join("index"))?, index_before);
    assert_eq!(read(&fx.root, "a.txt")?, "second state");
    Ok(())
}

#[test]
fn switches_clean_branches_with_directory_file_transitions_and_refuses_dirty_or_locked(
) -> TestResult {
    if !git_available() {
        return Ok(());
    }
    let fx = Fixture::new()?;
    fx.init()?;
    write(&fx.root, "dir/a.txt", "main-a")?;
    write(&fx.root, "main_only.txt", "main only")?;
    write(&fx.root, "same.txt", "same everywhere")?;
    fx.git(&["add", "-A"])?;
    fx.git(&["commit", "-qm", "main files"])?;
    let main_oid = fx.git(&["rev-parse", "HEAD"])?;
    fx.git(&["switch", "-q", "-c", "feature"])?;
    fs::remove_file(fx.root.join("dir").join("a.txt"))?;
    fs::remove_dir(fx.root.join("dir"))?;
    write(&fx.root, "dir", "feature turns folder into file")?;
    fs::remove_file(fx.root.join("main_only.txt"))?;
    write(&fx.root, "feature_only.txt", "feature only")?;
    fx.git(&["add", "-A"])?;
    fx.git(&["commit", "-qm", "feature files"])?;
    let feature_oid = fx.git(&["rev-parse", "HEAD"])?;
    fx.git(&["switch", "-q", "main"])?;
    let feature_ref = fs::read(
        fx.root
            .join(".git")
            .join("refs")
            .join("heads")
            .join("feature"),
    )?;
    assert_eq!(fx.git(&["branch", "--show-current"])?, "main");
    let mut repo = Repository::discover(&fx.root)?;

    let switched = repo.switch_branch("feature")?;
    assert_eq!(switched.branch, "feature");
    assert_eq!(switched.reference, "refs/heads/feature");
    assert_eq!(switched.oid, feature_oid);
    assert!(switched.changed_paths >= 4);
    assert_eq!(fx.git(&["branch", "--show-current"])?, "feature");
    assert_eq!(fx.git(&["rev-parse", "HEAD"])?, feature_oid);
    assert_eq!(fx.git(&["rev-parse", "main"])?, main_oid);
    assert_eq!(
        fs::read(fx.root.join("dir"))?,
        b"feature turns folder into file"
    );
    assert_eq!(read(&fx.root, "feature_only.txt")?, "feature only");
    assert_eq!(read(&fx.root, "same.txt")?, "same everywhere");
    assert!(!fx.root.join("main_only.txt").exists());
    assert_eq!(fx.git(&["status", "--porcelain=v1"])?, "");
    assert_eq!(
        fs::read(
            fx.root
                .join(".git")
                .join("refs")
                .join("heads")
                .join("feature")
        )?,
        feature_ref
    );
    assert!(!fx.root.join(".git").join("HEAD.lock").exists());
    assert!(!fx.root.join(".git").join("index.lock").exists());

    let back = repo.switch_branch("main")?;
    assert_eq!(back.oid, main_oid);
    assert_eq!(fx.git(&["branch", "--show-current"])?, "main");
    assert_eq!(read(&fx.root, "dir/a.txt")?, "main-a");
    assert_eq!(read(&fx.root, "main_only.txt")?, "main only");
    assert!(!fx.root.join("feature_only.txt").exists());
    assert_eq!(fx.git(&["status", "--porcelain=v1"])?, "");
    assert_eq!(fx.git(&["rev-parse", "feature"])?, feature_oid);

    // Any dirty/untracked/staged state is refused before any worktree or ref write.
    write(&fx.root, "dir/a.txt", "dirty edit")?;
    let dirty_bytes = fs::read(fx.root.join("dir").join("a.txt"))?;
    let index_before = fs::read(fx.root.join(".git").join("index"))?;
    assert!(repo.switch_branch("feature").is_err());
    assert_eq!(fs::read(fx.root.join("dir").join("a.txt"))?, dirty_bytes);
    assert_eq!(fs::read(fx.root.join(".git").join("index"))?, index_before);
    assert_eq!(fx.git(&["branch", "--show-current"])?, "main");
    write(&fx.root, "dir/a.txt", "main-a")?;
    write(&fx.root, "untracked.txt", "new untracked")?;
    assert!(repo.switch_branch("feature").is_err());
    assert_eq!(read(&fx.root, "untracked.txt")?, "new untracked");
    fs::remove_file(fx.root.join("untracked.txt"))?;
    write(&fx.root, "dir/a.txt", "staged edit")?;
    fx.git(&["add", "dir/a.txt"])?;
    let staged_index = fs::read(fx.root.join(".git").join("index"))?;
    assert!(repo.switch_branch("feature").is_err());
    assert_eq!(fs::read(fx.root.join(".git").join("index"))?, staged_index);
    assert_eq!(read(&fx.root, "dir/a.txt")?, "staged edit");
    fx.git(&["reset", "--hard", "-q", "HEAD"])?;
    assert!(repo.status()?.staged.is_empty());

    let index_lock = fx.root.join(".git").join("index.lock");
    fs::write(&index_lock, b"foreign index lock")?;
    assert!(repo.switch_branch("feature").is_err());
    assert_eq!(fs::read(&index_lock)?, b"foreign index lock");
    fs::remove_file(&index_lock)?;
    let head_lock = fx.root.join(".git").join("HEAD.lock");
    fs::write(&head_lock, b"foreign HEAD lock")?;
    assert!(repo.switch_branch("feature").is_err());
    assert_eq!(fs::read(&head_lock)?, b"foreign HEAD lock");
    assert!(
        !index_lock.exists(),
        "its own index lock must be removed when HEAD lock fails"
    );
    assert_eq!(fx.git(&["branch", "--show-current"])?, "main");
    assert_eq!(read(&fx.root, "dir/a.txt")?, "main-a");
    fs::remove_file(&head_lock)?;
    assert_eq!(repo.switch_branch("feature")?.oid, feature_oid);
    Ok(())
}

#[test]
fn ignore_rules_drive_untracked_status_and_stage_all_with_safe_refusal() -> TestResult {
    if !git_available() {
        return Ok(());
    }
    let fx = Fixture::new()?;
    fx.init()?;
    let global_ignore = fx.home.join("global-ignore.txt");
    fs::write(&global_ignore, "*.global\nglobal-dir/\n")?;
    let global_config = fx.home.join("gitconfig");
    fs::write(
        &global_config,
        format!(
            "[core]\n\texcludesFile = {}\n",
            global_ignore.to_string_lossy().replace('\\', "/")
        ),
    )?;
    write(&fx.root, ".gitignore", "*.log\n!keep.log\nbuild/\ntemp/**\n/dist/\n.env*\nlocal-only.txt\nspace\\ name.txt\n!override.global\n")?;
    write(
        &fx.root,
        "sub/.gitignore",
        "*.tmp\n!nested-keep.tmp\n/rooted.txt\ndeep/ignored.txt\n",
    )?;
    fx.git(&["add", ".gitignore", "sub/.gitignore"])?;
    fs::create_dir_all(fx.root.join(".git").join("info"))?;
    write(
        &fx.root,
        ".git/info/exclude",
        "from-info.txt\nignored-by-info/\n",
    )?;
    write(&fx.root, ".env", "TRACKED=1\n")?;
    write(&fx.root, "tracked.log", "tracked log\n")?;
    write(&fx.root, "sub/tracked.tmp", "tracked temporary\n")?;
    fx.git(&["add", "-f", ".env", "tracked.log", "sub/tracked.tmp"])?;
    fx.git(&["commit", "-qm", "initial tracked state"])?;
    let head_before = fx.git(&["rev-parse", "HEAD"])?;

    for (path, content) in [
        (".env", "TRACKED=2\n"),
        ("tracked.log", "tracked log changed\n"),
        ("sub/tracked.tmp", "tracked temporary changed\n"),
        ("ignored.log", "ignored\n"),
        ("keep.log", "re-included by negation\n"),
        ("build/out.txt", "ignored build output\n"),
        ("temp/a/b.txt", "ignored by trailing globstar\n"),
        ("dist/out.bin", "root anchored directory\n"),
        ("local-only.txt", "ignored root file\n"),
        ("space name.txt", "escaped trailing space pattern\n"),
        ("cache.global", "ignored by global excludesFile\n"),
        ("override.global", "root .gitignore negates global rule\n"),
        (
            "global-dir/cache.txt",
            "ignored directory from global rule\n",
        ),
        ("from-info.txt", "ignored by info/exclude\n"),
        (
            "ignored-by-info/secret.txt",
            "ignored directory by info/exclude\n",
        ),
        ("sub/scratch.tmp", "ignored nested *.tmp\n"),
        ("sub/nested-keep.tmp", "negated nested rule\n"),
        ("sub/rooted.txt", "anchored nested rule\n"),
        (
            "sub/child/rooted.txt",
            "anchored rule must not match deeper file\n",
        ),
        ("sub/deep/ignored.txt", "ignored nested path rule\n"),
        ("sub/deep/keep.txt", "not ignored nested file\n"),
        ("sub/.env", "ignored nested .env\n"),
        ("staged.txt", "already staged before bulk stage\n"),
    ] {
        write(&fx.root, path, content)?;
    }
    fx.git(&["add", "staged.txt"])?;
    let staged_before = fx.git(&["ls-files", "-s", "staged.txt"])?;

    let mut repo = Repository::discover_with_global_config(&fx.root, Some(&global_config))?;
    let oracle: BTreeSet<String> = fx
        .git(&["ls-files", "--others", "--exclude-standard"])?
        .lines()
        .map(str::to_owned)
        .collect();
    let status = repo.status()?;
    let ours: BTreeSet<String> = status.untracked.iter().cloned().collect();
    assert_eq!(ours, oracle);
    assert!(ours.contains("keep.log"));
    assert!(ours.contains("override.global"));
    assert!(ours.contains("sub/nested-keep.tmp"));
    assert!(ours.contains("sub/child/rooted.txt"));
    for ignored in [
        "ignored.log",
        "build/out.txt",
        "temp/a/b.txt",
        "dist/out.bin",
        "local-only.txt",
        "space name.txt",
        "cache.global",
        "global-dir/cache.txt",
        "from-info.txt",
        "ignored-by-info/secret.txt",
        "sub/scratch.tmp",
        "sub/rooted.txt",
        "sub/ignored/deep/ignored.txt",
        "sub/deep/ignored.txt",
        "sub/.env",
    ] {
        assert!(
            !ours.contains(ignored),
            "ignored path was reported untracked: {ignored}"
        );
    }
    let unstaged_paths: BTreeSet<&str> = status
        .unstaged
        .iter()
        .map(|change| change.path.as_str())
        .collect();
    assert!(
        unstaged_paths.contains(".env"),
        "tracked ignored file must still be tracked"
    );
    assert!(unstaged_paths.contains("sub/tracked.tmp"));
    assert!(unstaged_paths.contains("tracked.log"));

    let outcome = repo.stage_all()?;
    assert!(!outcome.paths.is_empty());
    let index_after = fx.git(&["ls-files"])?;
    let indexed: BTreeSet<&str> = index_after.lines().collect();
    for ignored in [
        "ignored.log",
        "build/out.txt",
        "temp/a/b.txt",
        "dist/out.bin",
        "local-only.txt",
        "space name.txt",
        "cache.global",
        "global-dir/cache.txt",
        "from-info.txt",
        "ignored-by-info/secret.txt",
        "sub/scratch.tmp",
        "sub/rooted.txt",
        "sub/deep/ignored.txt",
        "sub/.env",
    ] {
        assert!(
            !indexed.contains(ignored),
            "ignored path was staged: {ignored}"
        );
    }
    for included in [
        "keep.log",
        "override.global",
        "sub/nested-keep.tmp",
        "sub/child/rooted.txt",
    ] {
        assert!(
            indexed.contains(included),
            "non-ignored untracked path was not staged: {included}"
        );
    }
    assert_eq!(fx.git(&["ls-files", "-s", "staged.txt"])?, staged_before);
    assert_eq!(fx.git(&["rev-parse", "HEAD"])?, head_before);
    assert_eq!(
        fx.git(&["ls-files", "--others", "--exclude-standard"])?,
        "",
        "stage-all should leave no non-ignored untracked files"
    );
    assert_eq!(
        fx.git(&["diff", "--name-only"])?,
        "",
        "stage-all should leave no unstaged tracked changes"
    );
    assert!(git_status(&fx)?.contains("A  keep.log"));
    assert_eq!(read(&fx.root, ".env")?, "TRACKED=2\n");
    assert_eq!(read(&fx.root, "sub/.env")?, "ignored nested .env\n");

    // An unreadable ignore rule must refuse bulk staging before touching the index or existing
    // staged content. Non-UTF-8 is treated as uncertain rather than guessed.
    write(&fx.root, "after.txt", "unstaged new file\n")?;
    let index_before_refusal = fs::read(fx.root.join(".git").join("index"))?;
    write(&fx.root, "sub/.gitignore", "*.tmp\n\u{00ff}\n")?;
    // Writing a non-UTF-8 rule with a valid Rust string is not enough; overwrite it with raw
    // bytes that are invalid UTF-8 so evaluation must fail instead of silently skipping a rule.
    fs::write(fx.root.join("sub").join(".gitignore"), [0xff, 0xfe, b'\n'])?;
    let refusal = repo.stage_all();
    assert!(
        refusal.is_err(),
        "unreliable ignore rules must refuse bulk staging"
    );
    assert_eq!(
        fs::read(fx.root.join(".git").join("index"))?,
        index_before_refusal
    );
    assert_eq!(fx.git(&["ls-files", "-s", "staged.txt"])?, staged_before);
    assert!(fx
        .git(&["ls-files"])?
        .lines()
        .all(|path| path != "after.txt"));
    Ok(())
}

fn git_status(fx: &Fixture) -> Result<String, Box<dyn Error>> {
    fx.git(&["status", "--porcelain=v1"])
}

#[test]
fn ignore_case_and_xdg_fallback_keep_secrets_out_of_status() -> TestResult {
    if !git_available() {
        return Ok(());
    }
    let fx = Fixture::new()?;
    fx.init()?;
    fx.git(&["config", "core.ignoreCase", "true"])?;
    let config = fx.home.join(".config/git/config");
    write(&fx.home, ".config/git/ignore", "*.private\n")?;
    write(&fx.root, ".gitignore", "config/.env*\n")?;
    write(&fx.root, "Config/.ENV.local", "dummy\n")?;
    write(&fx.root, "token.private", "dummy\n")?;
    let mut repo = Repository::discover_with_global_config(&fx.root, Some(&config))?;
    let files = repo.status()?.untracked;
    assert!(!files.iter().any(|p| p.ends_with(".ENV.local")));
    assert!(!files.iter().any(|p| p.ends_with(".private")));
    fx.git(&["config", "core.ignoreCase", "false"])?;
    assert!(repo
        .status()?
        .untracked
        .iter()
        .any(|p| p.ends_with(".ENV.local")));
    Ok(())
}
