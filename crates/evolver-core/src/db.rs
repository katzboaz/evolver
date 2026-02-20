use crate::types::*;
use rusqlite::{Connection, params};
use rusqlite_migration::{Migrations, M};
use thiserror::Error;

#[derive(Error, Debug)]
pub enum DbError {
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("Migration error: {0}")]
    Migration(#[from] rusqlite_migration::Error),
    #[error("Serialization error: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("Not found: {0}")]
    NotFound(String),
}

pub type DbResult<T> = Result<T, DbError>;

fn migrations() -> Migrations<'static> {
    Migrations::new(vec![
        M::up(
            "CREATE TABLE ideas (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                description TEXT NOT NULL,
                idea_type TEXT NOT NULL,
                complexity TEXT NOT NULL,
                rationale TEXT NOT NULL,
                files_likely_affected TEXT NOT NULL, -- JSON array
                status TEXT NOT NULL,
                pool TEXT NOT NULL,
                source_agent_id TEXT NOT NULL,
                generation INTEGER NOT NULL,
                scores TEXT, -- JSON nullable
                created_at TEXT NOT NULL
            );
            CREATE INDEX idx_ideas_generation ON ideas(generation);
            CREATE INDEX idx_ideas_status ON ideas(status);

            CREATE TABLE generations (
                id INTEGER PRIMARY KEY,
                phase TEXT NOT NULL,
                ideas TEXT NOT NULL, -- JSON array of idea IDs
                explore_exploit_ratio TEXT NOT NULL, -- JSON tuple
                discovery_axes TEXT NOT NULL, -- JSON array
                research_brief TEXT, -- JSON nullable
                failure_insights TEXT, -- JSON nullable
                started_at TEXT NOT NULL,
                completed_at TEXT,
                cost_usd REAL NOT NULL DEFAULT 0.0
            );

            CREATE TABLE worker_runs (
                idea_id TEXT PRIMARY KEY,
                agent_id TEXT NOT NULL,
                status TEXT NOT NULL,
                worktree_path TEXT NOT NULL,
                attempts INTEGER NOT NULL DEFAULT 0,
                token_usage TEXT NOT NULL, -- JSON
                started_at TEXT NOT NULL,
                completed_at TEXT
            );

            CREATE TABLE failure_records (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                idea_id TEXT NOT NULL,
                reason TEXT NOT NULL,
                details TEXT NOT NULL,
                created_at TEXT NOT NULL
            );
            CREATE INDEX idx_failures_idea ON failure_records(idea_id);

            CREATE TABLE failure_patterns (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                pattern_type TEXT NOT NULL, -- anti_pattern, dependency, recommendation
                data TEXT NOT NULL, -- JSON
                generation INTEGER NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TABLE research_findings (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                topic TEXT NOT NULL,
                axis TEXT NOT NULL,
                summary TEXT NOT NULL,
                source_url TEXT NOT NULL,
                relevance_score REAL NOT NULL,
                actionable_insights TEXT NOT NULL, -- JSON array
                generation INTEGER NOT NULL,
                created_at TEXT NOT NULL
            );
            CREATE INDEX idx_research_axis ON research_findings(axis);

            CREATE TABLE evaluation_scores (
                idea_id TEXT NOT NULL,
                evaluator_agent_id TEXT NOT NULL,
                implementation_score REAL,
                quality_score REAL,
                usefulness_score REAL,
                mission_score REAL,
                aggregate_score REAL,
                feedback TEXT,
                comparison TEXT,
                created_at TEXT NOT NULL,
                PRIMARY KEY (idea_id, evaluator_agent_id)
            );

            CREATE TABLE steering (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                prompt TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );"
        ),
        M::up(
            "ALTER TABLE ideas ADD COLUMN user_priority INTEGER NOT NULL DEFAULT 0;
             ALTER TABLE ideas ADD COLUMN source TEXT NOT NULL DEFAULT 'agent';

             DROP TABLE IF EXISTS steering;
             CREATE TABLE steering (
                 axis TEXT PRIMARY KEY,
                 weight INTEGER NOT NULL DEFAULT 5,
                 updated_at TEXT NOT NULL
             );
             INSERT INTO steering (axis, weight, updated_at) VALUES ('_merge_mode', 0, datetime('now'));"
        ),
    ])
}

pub struct ProjectDb {
    pub conn: Connection,
}

impl ProjectDb {
    pub fn open(path: &std::path::Path) -> DbResult<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;")?;
        let mut db = Self { conn };
        migrations().to_latest(&mut db.conn)?;
        Ok(db)
    }

    pub fn open_in_memory() -> DbResult<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch("PRAGMA busy_timeout=5000;")?;
        let mut db = Self { conn };
        migrations().to_latest(&mut db.conn)?;
        Ok(db)
    }

    // --- Ideas ---

    pub fn insert_idea(&self, idea: &Idea) -> DbResult<()> {
        self.conn.execute(
            "INSERT INTO ideas (id, title, description, idea_type, complexity, rationale,
             files_likely_affected, status, pool, source_agent_id, generation, scores, created_at,
             user_priority, source)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            params![
                idea.id.as_str(),
                idea.title,
                idea.description,
                serde_json::to_string(&idea.idea_type)?,
                serde_json::to_string(&idea.complexity)?,
                idea.rationale,
                serde_json::to_string(&idea.files_likely_affected)?,
                serde_json::to_string(&idea.status)?,
                serde_json::to_string(&idea.pool)?,
                idea.source_agent_id.as_str(),
                idea.generation,
                idea.scores.as_ref().map(|s| serde_json::to_string(s)).transpose()?,
                idea.created_at.to_rfc3339(),
                idea.user_priority,
                idea.source,
            ],
        )?;
        Ok(())
    }

    pub fn get_idea(&self, id: &IdeaId) -> DbResult<Option<Idea>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, description, idea_type, complexity, rationale,
             files_likely_affected, status, pool, source_agent_id, generation, scores, created_at,
             user_priority, source
             FROM ideas WHERE id = ?1"
        )?;
        let mut rows = stmt.query(params![id.as_str()])?;
        match rows.next()? {
            Some(row) => Ok(Some(Self::row_to_idea(row)?)),
            None => Ok(None),
        }
    }

    pub fn update_idea_status(&self, id: &IdeaId, status: IdeaStatus) -> DbResult<()> {
        self.conn.execute(
            "UPDATE ideas SET status = ?1 WHERE id = ?2",
            params![serde_json::to_string(&status)?, id.as_str()],
        )?;
        Ok(())
    }

    /// Atomically update idea status only if the current status matches `expected`.
    /// Returns `Ok(true)` if the row was updated, `Ok(false)` if the status didn't match
    /// (or the idea doesn't exist).
    pub fn compare_and_swap_idea_status(
        &self,
        id: &IdeaId,
        expected: IdeaStatus,
        new_status: IdeaStatus,
    ) -> DbResult<bool> {
        let rows = self.conn.execute(
            "UPDATE ideas SET status = ?1 WHERE id = ?2 AND status = ?3",
            params![
                serde_json::to_string(&new_status)?,
                id.as_str(),
                serde_json::to_string(&expected)?,
            ],
        )?;
        Ok(rows > 0)
    }

    pub fn list_all_ideas(&self) -> DbResult<Vec<Idea>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, description, idea_type, complexity, rationale,
             files_likely_affected, status, pool, source_agent_id, generation, scores, created_at,
             user_priority, source
             FROM ideas ORDER BY created_at"
        )?;
        let rows = stmt.query_map([], |row| {
            Self::row_to_idea(row).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
        })?;
        let mut ideas = Vec::new();
        for row in rows {
            ideas.push(row?);
        }
        Ok(ideas)
    }

    pub fn list_ideas_by_generation(&self, generation: u32) -> DbResult<Vec<Idea>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, description, idea_type, complexity, rationale,
             files_likely_affected, status, pool, source_agent_id, generation, scores, created_at,
             user_priority, source
             FROM ideas WHERE generation = ?1 ORDER BY created_at"
        )?;
        let rows = stmt.query_map(params![generation], |row| {
            Self::row_to_idea(row).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
        })?;
        let mut ideas = Vec::new();
        for row in rows {
            ideas.push(row?);
        }
        Ok(ideas)
    }

    fn row_to_idea(row: &rusqlite::Row) -> DbResult<Idea> {
        let id_str: String = row.get(0)?;
        let scores_str: Option<String> = row.get(11)?;
        let files_str: String = row.get(6)?;
        let status_str: String = row.get(7)?;
        let pool_str: String = row.get(8)?;
        let type_str: String = row.get(3)?;
        let complexity_str: String = row.get(4)?;
        let agent_str: String = row.get(9)?;
        let created_str: String = row.get(12)?;

        Ok(Idea {
            id: serde_json::from_str(&format!("\"{id_str}\""))?,
            title: row.get(1)?,
            description: row.get(2)?,
            idea_type: serde_json::from_str(&type_str)?,
            complexity: serde_json::from_str(&complexity_str)?,
            rationale: row.get(5)?,
            files_likely_affected: serde_json::from_str(&files_str)?,
            status: serde_json::from_str(&status_str)?,
            pool: serde_json::from_str(&pool_str)?,
            source_agent_id: serde_json::from_str(&format!("\"{agent_str}\""))?,
            generation: row.get(10)?,
            scores: scores_str.map(|s| serde_json::from_str(&s)).transpose()?,
            created_at: chrono::DateTime::parse_from_rfc3339(&created_str)
                .map(|dt| dt.with_timezone(&chrono::Utc))
                .map_err(|e| DbError::NotFound(e.to_string()))?,
            user_priority: row.get(13)?,
            source: row.get(14)?,
        })
    }

    // --- Idea Priority ---

    pub fn update_idea_priority(&self, id: &IdeaId, priority: i32) -> DbResult<()> {
        self.conn.execute(
            "UPDATE ideas SET user_priority = ?1 WHERE id = ?2",
            params![priority, id.as_str()],
        )?;
        Ok(())
    }

    // --- Steering ---

    pub fn get_steering_axes(&self) -> DbResult<Vec<SteeringAxis>> {
        let mut stmt = self.conn.prepare(
            "SELECT axis, weight, updated_at FROM steering WHERE axis NOT LIKE '\\_%' ESCAPE '\\' ORDER BY axis"
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(SteeringAxis {
                axis: row.get(0)?,
                weight: row.get(1)?,
                updated_at: row.get(2)?,
            })
        })?;
        let mut axes = Vec::new();
        for row in rows { axes.push(row?); }
        Ok(axes)
    }

    pub fn set_steering_weight(&self, axis: &str, weight: u32) -> DbResult<()> {
        self.conn.execute(
            "INSERT INTO steering (axis, weight, updated_at) VALUES (?1, ?2, datetime('now'))
             ON CONFLICT(axis) DO UPDATE SET weight = ?2, updated_at = datetime('now')",
            params![axis, weight],
        )?;
        Ok(())
    }

    pub fn get_merge_mode(&self) -> DbResult<MergeMode> {
        let weight: u32 = self.conn.query_row(
            "SELECT weight FROM steering WHERE axis = '_merge_mode'",
            [],
            |row| row.get(0),
        ).unwrap_or(0);
        Ok(if weight == 1 { MergeMode::Manual } else { MergeMode::Auto })
    }

    pub fn set_merge_mode(&self, mode: MergeMode) -> DbResult<()> {
        let weight = match mode { MergeMode::Auto => 0, MergeMode::Manual => 1 };
        self.set_steering_weight("_merge_mode", weight)
    }

    pub fn seed_steering_axes(&self, axes: &[String]) -> DbResult<()> {
        for axis in axes {
            self.conn.execute(
                "INSERT OR IGNORE INTO steering (axis, weight, updated_at) VALUES (?1, 5, datetime('now'))",
                params![axis],
            )?;
        }
        Ok(())
    }

    // --- Failure Records ---

    pub fn insert_failure_record(&self, idea_id: &IdeaId, reason: &str, details: &str) -> DbResult<()> {
        self.conn.execute(
            "INSERT INTO failure_records (idea_id, reason, details, created_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![idea_id.as_str(), reason, details, chrono::Utc::now().to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn list_failure_records(&self) -> DbResult<Vec<FailureRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT idea_id, reason, details, created_at FROM failure_records ORDER BY created_at DESC"
        )?;
        let rows = stmt.query_map([], |row| {
            let id_str: String = row.get(0)?;
            let created_str: String = row.get(3)?;
            Ok(FailureRecord {
                idea_id: id_str,
                reason: row.get(1)?,
                details: row.get(2)?,
                created_at: created_str,
            })
        })?;
        let mut records = Vec::new();
        for row in rows {
            records.push(row?);
        }
        Ok(records)
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct FailureRecord {
    pub idea_id: String,
    pub reason: String,
    pub details: String,
    pub created_at: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_db() -> ProjectDb {
        ProjectDb::open_in_memory().unwrap()
    }

    fn make_test_idea() -> Idea {
        Idea {
            id: IdeaId::new(),
            title: "Test idea".to_string(),
            description: "A test".to_string(),
            idea_type: IdeaType::Feature,
            complexity: Complexity::Small,
            rationale: "Testing".to_string(),
            files_likely_affected: vec!["src/main.rs".into()],
            status: IdeaStatus::Queued,
            pool: Pool::Exploit,
            source_agent_id: AgentId::new(),
            generation: 1,
            scores: None,
            created_at: chrono::Utc::now(),
            user_priority: 0,
            source: "agent".to_string(),
        }
    }

    #[test]
    fn test_db_initialization() {
        let db = test_db();
        // Should not panic -- schema was created
        let count: i64 = db.conn.query_row("SELECT COUNT(*) FROM ideas", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 0);
    }

    #[test]
    fn test_insert_and_get_idea() {
        let db = test_db();
        let idea = make_test_idea();
        db.insert_idea(&idea).unwrap();
        let fetched = db.get_idea(&idea.id).unwrap().unwrap();
        assert_eq!(fetched.title, "Test idea");
        assert_eq!(fetched.status, IdeaStatus::Queued);
        assert_eq!(fetched.user_priority, 0);
        assert_eq!(fetched.source, "agent");
    }

    #[test]
    fn test_update_idea_status() {
        let db = test_db();
        let mut idea = make_test_idea();
        idea.title = "Updatable".to_string();
        idea.description = "Will update".to_string();
        idea.idea_type = IdeaType::Bug;
        db.insert_idea(&idea).unwrap();
        db.update_idea_status(&idea.id, IdeaStatus::Executing).unwrap();
        let fetched = db.get_idea(&idea.id).unwrap().unwrap();
        assert_eq!(fetched.status, IdeaStatus::Executing);
    }

    #[test]
    fn test_list_ideas_by_generation() {
        let db = test_db();
        for i in 0..5 {
            let mut idea = make_test_idea();
            idea.title = format!("Idea {i}");
            idea.generation = if i < 3 { 1 } else { 2 };
            db.insert_idea(&idea).unwrap();
        }
        let gen1 = db.list_ideas_by_generation(1).unwrap();
        assert_eq!(gen1.len(), 3);
        let gen2 = db.list_ideas_by_generation(2).unwrap();
        assert_eq!(gen2.len(), 2);
    }

    #[test]
    fn test_insert_and_get_failure_record() {
        let db = test_db();
        let idea_id = IdeaId::new();
        db.insert_failure_record(&idea_id, "Build failed", "compiler error in main.rs").unwrap();
        let failures = db.list_failure_records().unwrap();
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].reason, "Build failed");
    }

    #[test]
    fn test_update_idea_priority() {
        let db = test_db();
        let idea = make_test_idea();
        db.insert_idea(&idea).unwrap();
        db.update_idea_priority(&idea.id, 2).unwrap();
        let fetched = db.get_idea(&idea.id).unwrap().unwrap();
        assert_eq!(fetched.user_priority, 2);
    }

    #[test]
    fn test_steering_crud() {
        let db = test_db();
        db.set_steering_weight("security", 8).unwrap();
        db.set_steering_weight("testing", 3).unwrap();
        let axes = db.get_steering_axes().unwrap();
        assert_eq!(axes.len(), 2);
        assert_eq!(axes[0].axis, "security");
        assert_eq!(axes[0].weight, 8);
    }

    #[test]
    fn test_merge_mode_default_auto() {
        let db = test_db();
        assert_eq!(db.get_merge_mode().unwrap(), MergeMode::Auto);
    }

    #[test]
    fn test_merge_mode_toggle() {
        let db = test_db();
        db.set_merge_mode(MergeMode::Manual).unwrap();
        assert_eq!(db.get_merge_mode().unwrap(), MergeMode::Manual);
        db.set_merge_mode(MergeMode::Auto).unwrap();
        assert_eq!(db.get_merge_mode().unwrap(), MergeMode::Auto);
    }

    #[test]
    fn test_seed_steering_axes() {
        let db = test_db();
        let axes = vec!["security".to_string(), "testing".to_string(), "performance".to_string()];
        db.seed_steering_axes(&axes).unwrap();
        let fetched = db.get_steering_axes().unwrap();
        assert_eq!(fetched.len(), 3);
        // All should have default weight of 5
        for axis in &fetched {
            assert_eq!(axis.weight, 5);
        }
        // Seeding again should not change existing weights
        db.set_steering_weight("security", 8).unwrap();
        db.seed_steering_axes(&axes).unwrap();
        let fetched = db.get_steering_axes().unwrap();
        let security = fetched.iter().find(|a| a.axis == "security").unwrap();
        assert_eq!(security.weight, 8); // unchanged by re-seed
    }

    #[test]
    fn test_busy_timeout_is_set() {
        let db = test_db();
        let timeout: i64 = db.conn.query_row(
            "PRAGMA busy_timeout",
            [],
            |row| row.get(0),
        ).unwrap();
        assert_eq!(timeout, 5000);
    }

    #[test]
    fn test_insert_idea_with_user_source() {
        let db = test_db();
        let mut idea = make_test_idea();
        idea.user_priority = 1;
        idea.source = "user".to_string();
        db.insert_idea(&idea).unwrap();
        let fetched = db.get_idea(&idea.id).unwrap().unwrap();
        assert_eq!(fetched.user_priority, 1);
        assert_eq!(fetched.source, "user");
    }
}
