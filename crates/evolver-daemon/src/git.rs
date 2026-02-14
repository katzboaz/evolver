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
    pub fn create_worktree(&self, name: &str) -> Result<PathBuf> {
        let worktree_path = self.worktree_root.join(name);
        let branch_name = format!("evolver/{name}");

        // Create the parent directory if needed
        std::fs::create_dir_all(&self.worktree_root)
            .context("failed to create worktree root directory")?;

        // Create the worktree with a new branch
        let output = Command::new("git")
            .args(["worktree", "add", "-b", &branch_name])
            .arg(&worktree_path)
            .current_dir(&self.repo_path)
            .output()
            .context("failed to run git worktree add")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!("git worktree add failed: {stderr}");
        }

        Ok(worktree_path)
    }

    /// Remove a worktree and delete its branch.
    pub fn remove_worktree(&self, name: &str) -> Result<()> {
        let worktree_path = self.worktree_root.join(name);
        let branch_name = format!("evolver/{name}");

        // Remove the worktree
        let output = Command::new("git")
            .args(["worktree", "remove", "--force"])
            .arg(&worktree_path)
            .current_dir(&self.repo_path)
            .output()
            .context("failed to run git worktree remove")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!("git worktree remove failed: {stderr}");
        }

        // Delete the branch
        let output = Command::new("git")
            .args(["branch", "-D", &branch_name])
            .current_dir(&self.repo_path)
            .output()
            .context("failed to run git branch -D")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!("git branch -D failed: {stderr}");
        }

        Ok(())
    }

    /// List all active evolver worktrees.
    pub fn list_worktrees(&self) -> Result<Vec<WorktreeInfo>> {
        let output = Command::new("git")
            .args(["worktree", "list", "--porcelain"])
            .current_dir(&self.repo_path)
            .output()
            .context("failed to run git worktree list")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!("git worktree list failed: {stderr}");
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut worktrees = Vec::new();

        // Parse porcelain output - each worktree is a block separated by blank lines.
        // Format:
        //   worktree <path>
        //   HEAD <sha>
        //   branch refs/heads/<branch>
        //   <blank line>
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
                // Only include evolver worktrees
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
    }

    /// Get diff of worktree against the main branch.
    pub fn diff_worktree(&self, name: &str) -> Result<String> {
        let branch_name = format!("evolver/{name}");

        // Find the main branch name (could be main or master)
        let main_branch = self.detect_main_branch()?;

        let output = Command::new("git")
            .args(["diff", &main_branch, &branch_name])
            .current_dir(&self.repo_path)
            .output()
            .context("failed to run git diff")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!("git diff failed: {stderr}");
        }

        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    }

    /// Create a worktree on a new branch. The branch is created from HEAD.
    /// Returns the worktree path.
    ///
    /// Unlike `create_worktree`, this takes an explicit branch name (e.g.
    /// `"evolver/idea-abcd1234"`) and does not prepend `evolver/`.
    pub fn create_worktree_branch(&self, branch_name: &str) -> Result<PathBuf> {
        let worktree_path = self.worktree_root.join(branch_name);

        // Create the parent directory if needed
        if let Some(parent) = worktree_path.parent() {
            std::fs::create_dir_all(parent)
                .context("failed to create worktree parent directory")?;
        }

        let output = Command::new("git")
            .args(["worktree", "add", "-b", branch_name])
            .arg(&worktree_path)
            .current_dir(&self.repo_path)
            .output()
            .context("failed to run git worktree add -b")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!("git worktree add -b failed: {stderr}");
        }

        Ok(worktree_path)
    }

    /// Check out an existing branch into a new worktree (no `-b`).
    /// Returns the worktree path.
    pub fn checkout_worktree_branch(&self, branch_name: &str) -> Result<PathBuf> {
        let worktree_path = self.worktree_root.join(branch_name);

        // Create the parent directory if needed
        if let Some(parent) = worktree_path.parent() {
            std::fs::create_dir_all(parent)
                .context("failed to create worktree parent directory")?;
        }

        let output = Command::new("git")
            .args(["worktree", "add"])
            .arg(&worktree_path)
            .arg(branch_name)
            .current_dir(&self.repo_path)
            .output()
            .context("failed to run git worktree add (checkout)")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!("git worktree add (checkout) failed: {stderr}");
        }

        Ok(worktree_path)
    }

    /// Commit all changes in a worktree with the given message.
    /// Returns the commit hash.
    ///
    /// `worktree_name` is used to locate the worktree under `worktree_root`.
    pub fn commit_worktree(&self, worktree_name: &str, message: &str) -> Result<String> {
        let worktree_path = self.worktree_root.join(worktree_name);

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
                "commit", "-m", message, "--allow-empty",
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
    }

    /// Merge a branch into the current branch (main) with `--no-ff`.
    /// Aborts the merge and returns an error if there are conflicts.
    pub fn merge_branch(&self, branch_name: &str) -> Result<()> {
        let output = Command::new("git")
            .args([
                "-c", "user.name=evolver",
                "-c", "user.email=evolver@local",
                "merge", "--no-ff", "-m",
                &format!("evolver: merge {}", branch_name),
                branch_name,
            ])
            .current_dir(&self.repo_path)
            .output()
            .context("failed to run git merge")?;

        if !output.status.success() {
            // Abort the failed merge
            let _ = Command::new("git")
                .args(["merge", "--abort"])
                .current_dir(&self.repo_path)
                .output();
            let stderr = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!("merge failed: {stderr}");
        }

        Ok(())
    }

    /// Delete a local branch.
    pub fn delete_branch(&self, branch_name: &str) -> Result<()> {
        let output = Command::new("git")
            .args(["branch", "-D", branch_name])
            .current_dir(&self.repo_path)
            .output()
            .context("failed to run git branch -D")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!("git branch -D failed: {stderr}");
        }

        Ok(())
    }

    /// Remove a worktree without deleting its branch.
    ///
    /// This is used in the branch workflow where we want to keep the branch
    /// alive for later validation/merge even after the worktree is removed.
    pub fn remove_worktree_keep_branch(&self, name: &str) -> Result<()> {
        let worktree_path = self.worktree_root.join(name);

        let output = Command::new("git")
            .args(["worktree", "remove", "--force"])
            .arg(&worktree_path)
            .current_dir(&self.repo_path)
            .output()
            .context("failed to run git worktree remove")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!("git worktree remove failed: {stderr}");
        }

        Ok(())
    }

    /// Detect the main branch name (main, master, or whatever HEAD points to).
    fn detect_main_branch(&self) -> Result<String> {
        // Try to get the branch HEAD is on in the main worktree
        let output = Command::new("git")
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .current_dir(&self.repo_path)
            .output()
            .context("failed to detect main branch")?;

        if output.status.success() {
            let branch = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !branch.is_empty() && branch != "HEAD" {
                return Ok(branch);
            }
        }

        // Fallback: try common names
        for name in &["main", "master"] {
            let output = Command::new("git")
                .args(["rev-parse", "--verify", name])
                .current_dir(&self.repo_path)
                .output()?;
            if output.status.success() {
                return Ok(name.to_string());
            }
        }

        anyhow::bail!("could not detect main branch")
    }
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

    #[test]
    fn test_create_and_list_worktrees() {
        let repo_dir = setup_git_repo();
        let git = GitManager::new(repo_dir.path()).unwrap();
        git.create_worktree("idea-0001").unwrap();
        let worktrees = git.list_worktrees().unwrap();
        assert!(worktrees.iter().any(|w| w.name == "idea-0001"));
    }

    #[test]
    fn test_remove_worktree() {
        let repo_dir = setup_git_repo();
        let git = GitManager::new(repo_dir.path()).unwrap();
        git.create_worktree("idea-0002").unwrap();
        git.remove_worktree("idea-0002").unwrap();
        let worktrees = git.list_worktrees().unwrap();
        assert!(!worktrees.iter().any(|w| w.name == "idea-0002"));
    }

    #[test]
    fn test_worktree_path() {
        let repo_dir = setup_git_repo();
        let git = GitManager::new(repo_dir.path()).unwrap();
        let path = git.create_worktree("idea-0003").unwrap();
        assert!(path.exists());
        assert!(path.join(".git").exists());
    }

    #[test]
    fn test_diff_worktree_empty() {
        let repo_dir = setup_git_repo();
        let git = GitManager::new(repo_dir.path()).unwrap();
        git.create_worktree("idea-0004").unwrap();
        // No changes in worktree yet, so diff should be empty
        let diff = git.diff_worktree("idea-0004").unwrap();
        assert!(diff.is_empty());
    }

    #[test]
    fn test_new_fails_on_non_repo() {
        let dir = TempDir::new().unwrap();
        let result = GitManager::new(dir.path());
        assert!(result.is_err());
    }

    #[test]
    fn test_create_worktree_branch() {
        let repo_dir = setup_git_repo();
        let git = GitManager::new(repo_dir.path()).unwrap();
        let path = git.create_worktree_branch("evolver/idea-abcd1234").unwrap();
        assert!(path.exists());
        assert!(path.join(".git").exists());
    }

    #[test]
    fn test_checkout_worktree_branch() {
        let repo_dir = setup_git_repo();
        let git = GitManager::new(repo_dir.path()).unwrap();

        // First create a branch via worktree, then remove worktree but keep branch
        let path = git.create_worktree_branch("evolver/idea-checkout").unwrap();
        assert!(path.exists());
        git.remove_worktree_keep_branch("evolver/idea-checkout").unwrap();

        // Now checkout the existing branch into a new worktree
        let path2 = git.checkout_worktree_branch("evolver/idea-checkout").unwrap();
        assert!(path2.exists());
        assert!(path2.join(".git").exists());
    }

    #[test]
    fn test_commit_worktree() {
        let repo_dir = setup_git_repo();
        let git = GitManager::new(repo_dir.path()).unwrap();
        let path = git.create_worktree_branch("evolver/idea-commit").unwrap();

        // Create a file in the worktree
        std::fs::write(path.join("test.txt"), "hello").unwrap();

        // Commit and verify we get a hash
        let hash = git.commit_worktree("evolver/idea-commit", "test commit").unwrap();
        assert!(!hash.is_empty());
        assert!(hash.len() >= 7); // at least short hash length
    }

    #[test]
    fn test_merge_branch() {
        let repo_dir = setup_git_repo();
        let git = GitManager::new(repo_dir.path()).unwrap();
        let path = git.create_worktree_branch("evolver/idea-merge").unwrap();

        // Make a change and commit
        std::fs::write(path.join("feature.txt"), "new feature").unwrap();
        git.commit_worktree("evolver/idea-merge", "add feature").unwrap();

        // Remove worktree but keep branch
        git.remove_worktree_keep_branch("evolver/idea-merge").unwrap();

        // Merge into main
        git.merge_branch("evolver/idea-merge").unwrap();

        // Verify the file exists in the main worktree after merge
        assert!(repo_dir.path().join("feature.txt").exists());
    }

    #[test]
    fn test_delete_branch() {
        let repo_dir = setup_git_repo();
        let git = GitManager::new(repo_dir.path()).unwrap();
        let _path = git.create_worktree_branch("evolver/idea-delete").unwrap();

        // Remove worktree first (can't delete a branch that has a worktree)
        git.remove_worktree_keep_branch("evolver/idea-delete").unwrap();

        // Delete the branch
        git.delete_branch("evolver/idea-delete").unwrap();

        // Verify branch is gone by trying to delete again (should fail)
        let result = git.delete_branch("evolver/idea-delete");
        assert!(result.is_err());
    }

    #[test]
    fn test_remove_worktree_keep_branch() {
        let repo_dir = setup_git_repo();
        let git = GitManager::new(repo_dir.path()).unwrap();
        let path = git.create_worktree_branch("evolver/idea-keep").unwrap();

        // Make a change and commit so the branch diverges from main
        std::fs::write(path.join("kept.txt"), "data").unwrap();
        git.commit_worktree("evolver/idea-keep", "keep me").unwrap();

        // Remove worktree but keep branch
        git.remove_worktree_keep_branch("evolver/idea-keep").unwrap();
        assert!(!path.exists());

        // Branch should still be alive - we can check out again
        let path2 = git.checkout_worktree_branch("evolver/idea-keep").unwrap();
        assert!(path2.exists());
        // The committed file should be there
        assert!(path2.join("kept.txt").exists());
    }
}
