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
    ])
}

pub struct ProjectDb {
    pub conn: Connection,
}

impl ProjectDb {
    pub fn open(path: &std::path::Path) -> DbResult<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")?;
        let mut db = Self { conn };
        migrations().to_latest(&mut db.conn)?;
        Ok(db)
    }

    pub fn open_in_memory() -> DbResult<Self> {
        let conn = Connection::open_in_memory()?;
        let mut db = Self { conn };
        migrations().to_latest(&mut db.conn)?;
        Ok(db)
    }

    // --- Ideas ---

    pub fn insert_idea(&self, idea: &Idea) -> DbResult<()> {
        self.conn.execute(
            "INSERT INTO ideas (id, title, description, idea_type, complexity, rationale,
             files_likely_affected, status, pool, source_agent_id, generation, scores, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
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
            ],
        )?;
        Ok(())
    }

    pub fn get_idea(&self, id: &IdeaId) -> DbResult<Option<Idea>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, description, idea_type, complexity, rationale,
             files_likely_affected, status, pool, source_agent_id, generation, scores, created_at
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

    pub fn list_all_ideas(&self) -> DbResult<Vec<Idea>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, description, idea_type, complexity, rationale,
             files_likely_affected, status, pool, source_agent_id, generation, scores, created_at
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
             files_likely_affected, status, pool, source_agent_id, generation, scores, created_at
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
        })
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
        let idea = Idea {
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
        };
        db.insert_idea(&idea).unwrap();
        let fetched = db.get_idea(&idea.id).unwrap().unwrap();
        assert_eq!(fetched.title, "Test idea");
        assert_eq!(fetched.status, IdeaStatus::Queued);
    }

    #[test]
    fn test_update_idea_status() {
        let db = test_db();
        let idea = Idea {
            id: IdeaId::new(),
            title: "Updatable".to_string(),
            description: "Will update".to_string(),
            idea_type: IdeaType::Bug,
            complexity: Complexity::Small,
            rationale: "Test".to_string(),
            files_likely_affected: vec![],
            status: IdeaStatus::Queued,
            pool: Pool::Exploit,
            source_agent_id: AgentId::new(),
            generation: 1,
            scores: None,
            created_at: chrono::Utc::now(),
        };
        db.insert_idea(&idea).unwrap();
        db.update_idea_status(&idea.id, IdeaStatus::Executing).unwrap();
        let fetched = db.get_idea(&idea.id).unwrap().unwrap();
        assert_eq!(fetched.status, IdeaStatus::Executing);
    }

    #[test]
    fn test_list_ideas_by_generation() {
        let db = test_db();
        for i in 0..5 {
            let idea = Idea {
                id: IdeaId::new(),
                title: format!("Idea {i}"),
                description: "test".to_string(),
                idea_type: IdeaType::Feature,
                complexity: Complexity::Small,
                rationale: "test".to_string(),
                files_likely_affected: vec![],
                status: IdeaStatus::Queued,
                pool: Pool::Exploit,
                source_agent_id: AgentId::new(),
                generation: if i < 3 { 1 } else { 2 },
                scores: None,
                created_at: chrono::Utc::now(),
            };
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
}
