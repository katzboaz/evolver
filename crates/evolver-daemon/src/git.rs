use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Information about an active worktree.
#[derive(Debug, Clone)]
pub struct WorktreeInfo {
    pub name: String,
    pub path: PathBuf,
    pub branch: String,
}

/// Manages git worktrees for isolated evolution experiments.
///
/// Each worktree lives at `<repo>/.evolver/worktrees/<name>/` on a branch
/// named `evolver/<name>`.
pub struct GitManager {
    repo_path: PathBuf,
    worktree_root: PathBuf,
}

impl GitManager {
    /// Get the project/repo root path.
    pub fn project_path(&self) -> &Path {
        &self.repo_path
    }

    /// Open an existing git repository.
    pub fn new(repo_path: &Path) -> Result<Self> {
        // Validate it's a git repo by running git status
        let output = Command::new("git")
            .args(["rev-parse", "--git-dir"])
            .current_dir(repo_path)
            .output()
            .context("failed to run git")?;
        if !output.status.success() {
            anyhow::bail!(
                "not a git repository: {}",
                repo_path.display()
            );
        }

        let worktree_root = repo_path.join(".evolver").join("worktrees");
        Ok(Self {
            repo_path: repo_path.to_path_buf(),
            worktree_root,
        })
    }

    /// Create a new worktree at `.evolver/worktrees/<name>/` on branch `evolver/<name>`.
    ///
    /// Returns the path to the created worktree directory.
    pub async fn create_worktree(&self, name: &str) -> Result<PathBuf> {
        let worktree_path = self.worktree_root.join(name);
        let branch_name = format!("evolver/{name}");
        let repo_path = self.repo_path.clone();
        let worktree_root = self.worktree_root.clone();

        tokio::task::spawn_blocking(move || {
            // Create the parent directory if needed
            std::fs::create_dir_all(&worktree_root)
                .context("failed to create worktree root directory")?;

            // Create the worktree with a new branch
            let output = Command::new("git")
                .args(["worktree", "add", "-b", &branch_name])
                .arg(&worktree_path)
                .current_dir(&repo_path)
                .output()
                .context("failed to run git worktree add")?;

            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                anyhow::bail!("git worktree add failed: {stderr}");
            }

            Ok(worktree_path)
        }).await.map_err(|e| anyhow::anyhow!("join error: {}", e))?
    }

    /// Remove a worktree and delete its branch.
    pub async fn remove_worktree(&self, name: &str) -> Result<()> {
        let worktree_path = self.worktree_root.join(name);
        let branch_name = format!("evolver/{name}");
        let repo_path = self.repo_path.clone();

        tokio::task::spawn_blocking(move || {
            // Remove the worktree
            let output = Command::new("git")
                .args(["worktree", "remove", "--force"])
                .arg(&worktree_path)
                .current_dir(&repo_path)
                .output()
                .context("failed to run git worktree remove")?;

            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                anyhow::bail!("git worktree remove failed: {stderr}");
            }

            // Delete the branch
            let output = Command::new("git")
                .args(["branch", "-D", &branch_name])
                .current_dir(&repo_path)
                .output()
                .context("failed to run git branch -D")?;

            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                anyhow::bail!("git branch -D failed: {stderr}");
            }

            Ok(())
        }).await.map_err(|e| anyhow::anyhow!("join error: {}", e))?
    }

    /// List all active evolver worktrees.
    pub async fn list_worktrees(&self) -> Result<Vec<WorktreeInfo>> {
        let repo_path = self.repo_path.clone();

        tokio::task::spawn_blocking(move || {
            let output = Command::new("git")
                .args(["worktree", "list", "--porcelain"])
                .current_dir(&repo_path)
                .output()
                .context("failed to run git worktree list")?;

            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                anyhow::bail!("git worktree list failed: {stderr}");
            }

            let stdout = String::from_utf8_lossy(&output.stdout);
            let mut worktrees = Vec::new();

            for block in stdout.split("\n\n") {
                let mut path: Option<PathBuf> = None;
                let mut branch: Option<String> = None;

                for line in block.lines() {
                    if let Some(p) = line.strip_prefix("worktree ") {
                        path = Some(PathBuf::from(p));
                    } else if let Some(b) = line.strip_prefix("branch refs/heads/") {
                        branch = Some(b.to_string());
                    }
                }

                if let (Some(path), Some(branch)) = (path, branch) {
                    if let Some(name) = branch.strip_prefix("evolver/") {
                        worktrees.push(WorktreeInfo {
                            name: name.to_string(),
                            path,
                            branch,
                        });
                    }
                }
            }

            Ok(worktrees)
        }).await.map_err(|e| anyhow::anyhow!("join error: {}", e))?
    }

    /// Get diff of worktree against the main branch.
    pub async fn diff_worktree(&self, name: &str) -> Result<String> {
        let branch_name = format!("evolver/{name}");
        let repo_path = self.repo_path.clone();

        tokio::task::spawn_blocking(move || {
            let main_branch = detect_main_branch_sync(&repo_path)?;

            let output = Command::new("git")
                .args(["diff", &main_branch, &branch_name])
                .current_dir(&repo_path)
                .output()
                .context("failed to run git diff")?;

            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                anyhow::bail!("git diff failed: {stderr}");
            }

            Ok(String::from_utf8_lossy(&output.stdout).to_string())
        }).await.map_err(|e| anyhow::anyhow!("join error: {}", e))?
    }

    /// Create a worktree on a new branch. The branch is created from HEAD.
    /// Returns the worktree path.
    ///
    /// Unlike `create_worktree`, this takes an explicit branch name (e.g.
    /// `"evolver/idea-abcd1234"`) and does not prepend `evolver/`.
    pub async fn create_worktree_branch(&self, branch_name: &str) -> Result<PathBuf> {
        let worktree_path = self.worktree_root.join(branch_name);
        let repo_path = self.repo_path.clone();
        let branch_name = branch_name.to_string();

        tokio::task::spawn_blocking(move || {
            if let Some(parent) = worktree_path.parent() {
                std::fs::create_dir_all(parent)
                    .context("failed to create worktree parent directory")?;
            }

            let output = Command::new("git")
                .args(["worktree", "add", "-b", &branch_name])
                .arg(&worktree_path)
                .current_dir(&repo_path)
                .output()
                .context("failed to run git worktree add -b")?;

            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                anyhow::bail!("git worktree add -b failed: {stderr}");
            }

            Ok(worktree_path)
        }).await.map_err(|e| anyhow::anyhow!("join error: {}", e))?
    }

    /// Check out an existing branch into a new worktree (no `-b`).
    /// Returns the worktree path.
    pub async fn checkout_worktree_branch(&self, branch_name: &str) -> Result<PathBuf> {
        let worktree_path = self.worktree_root.join(branch_name);
        let repo_path = self.repo_path.clone();
        let branch_name = branch_name.to_string();

        tokio::task::spawn_blocking(move || {
            if let Some(parent) = worktree_path.parent() {
                std::fs::create_dir_all(parent)
                    .context("failed to create worktree parent directory")?;
            }

            let output = Command::new("git")
                .args(["worktree", "add"])
                .arg(&worktree_path)
                .arg(&branch_name)
                .current_dir(&repo_path)
                .output()
                .context("failed to run git worktree add (checkout)")?;

            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                anyhow::bail!("git worktree add (checkout) failed: {stderr}");
            }

            Ok(worktree_path)
        }).await.map_err(|e| anyhow::anyhow!("join error: {}", e))?
    }

    /// Commit all changes in a worktree with the given message.
    /// Returns the commit hash.
    ///
    /// `worktree_name` is used to locate the worktree under `worktree_root`.
    pub async fn commit_worktree(&self, worktree_name: &str, message: &str) -> Result<String> {
        let worktree_path = self.worktree_root.join(worktree_name);
        let message = message.to_string();

        tokio::task::spawn_blocking(move || {
            // git add -A
            let output = Command::new("git")
                .args(["add", "-A"])
                .current_dir(&worktree_path)
                .output()
                .context("failed to run git add -A in worktree")?;

            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                anyhow::bail!("git add -A failed: {stderr}");
            }

            // git commit
            let output = Command::new("git")
                .args([
                    "-c", "user.name=evolver",
                    "-c", "user.email=evolver@local",
                    "commit", "-m", &message, "--allow-empty",
                ])
                .current_dir(&worktree_path)
                .output()
                .context("failed to run git commit in worktree")?;

            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                anyhow::bail!("git commit failed: {stderr}");
            }

            // Get commit hash
            let hash_output = Command::new("git")
                .args(["rev-parse", "HEAD"])
                .current_dir(&worktree_path)
                .output()
                .context("failed to get commit hash")?;

            Ok(String::from_utf8_lossy(&hash_output.stdout).trim().to_string())
        }).await.map_err(|e| anyhow::anyhow!("join error: {}", e))?
    }

    /// Merge a branch into the current branch (main) with `--no-ff`.
    /// Aborts the merge and returns an error if there are conflicts.
    pub async fn merge_branch(&self, branch_name: &str) -> Result<()> {
        let repo_path = self.repo_path.clone();
        let branch_name = branch_name.to_string();

        tokio::task::spawn_blocking(move || {
            let output = Command::new("git")
                .args([
                    "-c", "user.name=evolver",
                    "-c", "user.email=evolver@local",
                    "merge", "--no-ff", "-m",
                    &format!("evolver: merge {}", branch_name),
                    &branch_name,
                ])
                .current_dir(&repo_path)
                .output()
                .context("failed to run git merge")?;

            if !output.status.success() {
                // Abort the failed merge
                let _ = Command::new("git")
                    .args(["merge", "--abort"])
                    .current_dir(&repo_path)
                    .output();
                let stderr = String::from_utf8_lossy(&output.stderr);
                anyhow::bail!("merge failed: {stderr}");
            }

            Ok(())
        }).await.map_err(|e| anyhow::anyhow!("join error: {}", e))?
    }

    /// Delete a local branch.
    pub async fn delete_branch(&self, branch_name: &str) -> Result<()> {
        let repo_path = self.repo_path.clone();
        let branch_name = branch_name.to_string();

        tokio::task::spawn_blocking(move || {
            let output = Command::new("git")
                .args(["branch", "-D", &branch_name])
                .current_dir(&repo_path)
                .output()
                .context("failed to run git branch -D")?;

            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                anyhow::bail!("git branch -D failed: {stderr}");
            }

            Ok(())
        }).await.map_err(|e| anyhow::anyhow!("join error: {}", e))?
    }

    /// Remove a worktree without deleting its branch.
    ///
    /// This is used in the branch workflow where we want to keep the branch
    /// alive for later validation/merge even after the worktree is removed.
    pub async fn remove_worktree_keep_branch(&self, name: &str) -> Result<()> {
        let worktree_path = self.worktree_root.join(name);
        let repo_path = self.repo_path.clone();

        tokio::task::spawn_blocking(move || {
            let output = Command::new("git")
                .args(["worktree", "remove", "--force"])
                .arg(&worktree_path)
                .current_dir(&repo_path)
                .output()
                .context("failed to run git worktree remove")?;

            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                anyhow::bail!("git worktree remove failed: {stderr}");
            }

            Ok(())
        }).await.map_err(|e| anyhow::anyhow!("join error: {}", e))?
    }
}

/// Detect the main branch name (main, master, or whatever HEAD points to).
/// Free function so it can be called inside `spawn_blocking` closures.
fn detect_main_branch_sync(repo_path: &Path) -> Result<String> {
    let output = Command::new("git")
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .current_dir(repo_path)
        .output()
        .context("failed to detect main branch")?;

    if output.status.success() {
        let branch = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !branch.is_empty() && branch != "HEAD" {
            return Ok(branch);
        }
    }

    for name in &["main", "master"] {
        let output = Command::new("git")
            .args(["rev-parse", "--verify", name])
            .current_dir(repo_path)
            .output()?;
        if output.status.success() {
            return Ok(name.to_string());
        }
    }

    anyhow::bail!("could not detect main branch")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn setup_git_repo() -> TempDir {
        let dir = TempDir::new().unwrap();
        Command::new("git")
            .args(["init"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        Command::new("git")
            .args(["-c", "user.name=Test", "-c", "user.email=test@test.com", "commit", "--allow-empty", "-m", "init"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        dir
    }

    #[tokio::test]
    async fn test_create_and_list_worktrees() {
        let repo_dir = setup_git_repo();
        let git = GitManager::new(repo_dir.path()).unwrap();
        git.create_worktree("idea-0001").await.unwrap();
        let worktrees = git.list_worktrees().await.unwrap();
        assert!(worktrees.iter().any(|w| w.name == "idea-0001"));
    }

    #[tokio::test]
    async fn test_remove_worktree() {
        let repo_dir = setup_git_repo();
        let git = GitManager::new(repo_dir.path()).unwrap();
        git.create_worktree("idea-0002").await.unwrap();
        git.remove_worktree("idea-0002").await.unwrap();
        let worktrees = git.list_worktrees().await.unwrap();
        assert!(!worktrees.iter().any(|w| w.name == "idea-0002"));
    }

    #[tokio::test]
    async fn test_worktree_path() {
        let repo_dir = setup_git_repo();
        let git = GitManager::new(repo_dir.path()).unwrap();
        let path = git.create_worktree("idea-0003").await.unwrap();
        assert!(path.exists());
        assert!(path.join(".git").exists());
    }

    #[tokio::test]
    async fn test_diff_worktree_empty() {
        let repo_dir = setup_git_repo();
        let git = GitManager::new(repo_dir.path()).unwrap();
        git.create_worktree("idea-0004").await.unwrap();
        // No changes in worktree yet, so diff should be empty
        let diff = git.diff_worktree("idea-0004").await.unwrap();
        assert!(diff.is_empty());
    }

    #[test]
    fn test_new_fails_on_non_repo() {
        let dir = TempDir::new().unwrap();
        let result = GitManager::new(dir.path());
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_create_worktree_branch() {
        let repo_dir = setup_git_repo();
        let git = GitManager::new(repo_dir.path()).unwrap();
        let path = git.create_worktree_branch("evolver/idea-abcd1234").await.unwrap();
        assert!(path.exists());
        assert!(path.join(".git").exists());
    }

    #[tokio::test]
    async fn test_checkout_worktree_branch() {
        let repo_dir = setup_git_repo();
        let git = GitManager::new(repo_dir.path()).unwrap();

        // First create a branch via worktree, then remove worktree but keep branch
        let path = git.create_worktree_branch("evolver/idea-checkout").await.unwrap();
        assert!(path.exists());
        git.remove_worktree_keep_branch("evolver/idea-checkout").await.unwrap();

        // Now checkout the existing branch into a new worktree
        let path2 = git.checkout_worktree_branch("evolver/idea-checkout").await.unwrap();
        assert!(path2.exists());
        assert!(path2.join(".git").exists());
    }

    #[tokio::test]
    async fn test_commit_worktree() {
        let repo_dir = setup_git_repo();
        let git = GitManager::new(repo_dir.path()).unwrap();
        let path = git.create_worktree_branch("evolver/idea-commit").await.unwrap();

        // Create a file in the worktree
        std::fs::write(path.join("test.txt"), "hello").unwrap();

        // Commit and verify we get a hash
        let hash = git.commit_worktree("evolver/idea-commit", "test commit").await.unwrap();
        assert!(!hash.is_empty());
        assert!(hash.len() >= 7); // at least short hash length
    }

    #[tokio::test]
    async fn test_merge_branch() {
        let repo_dir = setup_git_repo();
        let git = GitManager::new(repo_dir.path()).unwrap();
        let path = git.create_worktree_branch("evolver/idea-merge").await.unwrap();

        // Make a change and commit
        std::fs::write(path.join("feature.txt"), "new feature").unwrap();
        git.commit_worktree("evolver/idea-merge", "add feature").await.unwrap();

        // Remove worktree but keep branch
        git.remove_worktree_keep_branch("evolver/idea-merge").await.unwrap();

        // Merge into main
        git.merge_branch("evolver/idea-merge").await.unwrap();

        // Verify the file exists in the main worktree after merge
        assert!(repo_dir.path().join("feature.txt").exists());
    }

    #[tokio::test]
    async fn test_delete_branch() {
        let repo_dir = setup_git_repo();
        let git = GitManager::new(repo_dir.path()).unwrap();
        let _path = git.create_worktree_branch("evolver/idea-delete").await.unwrap();

        // Remove worktree first (can't delete a branch that has a worktree)
        git.remove_worktree_keep_branch("evolver/idea-delete").await.unwrap();

        // Delete the branch
        git.delete_branch("evolver/idea-delete").await.unwrap();

        // Verify branch is gone by trying to delete again (should fail)
        let result = git.delete_branch("evolver/idea-delete").await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_remove_worktree_keep_branch() {
        let repo_dir = setup_git_repo();
        let git = GitManager::new(repo_dir.path()).unwrap();
        let path = git.create_worktree_branch("evolver/idea-keep").await.unwrap();

        // Make a change and commit so the branch diverges from main
        std::fs::write(path.join("kept.txt"), "data").unwrap();
        git.commit_worktree("evolver/idea-keep", "keep me").await.unwrap();

        // Remove worktree but keep branch
        git.remove_worktree_keep_branch("evolver/idea-keep").await.unwrap();
        assert!(!path.exists());

        // Branch should still be alive - we can check out again
        let path2 = git.checkout_worktree_branch("evolver/idea-keep").await.unwrap();
        assert!(path2.exists());
        // The committed file should be there
        assert!(path2.join("kept.txt").exists());
    }
}
