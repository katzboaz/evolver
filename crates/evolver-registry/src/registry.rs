use evolver_core::types::{AgentDefinition, AgentId, AgentRole, AgentStatus};
use rusqlite::{params, Connection};
use rusqlite_migration::{Migrations, M};
use thiserror::Error;

#[derive(Error, Debug)]
pub enum RegistryError {
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("Migration error: {0}")]
    Migration(#[from] rusqlite_migration::Error),
    #[error("Serialization error: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("Not found: {0}")]
    NotFound(String),
}

pub type RegistryResult<T> = Result<T, RegistryError>;

fn migrations() -> Migrations<'static> {
    Migrations::new(vec![M::up(
        "CREATE TABLE agents (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            generation INTEGER NOT NULL,
            parent_id TEXT,
            role TEXT NOT NULL,
            system_prompt TEXT NOT NULL,
            tool_set TEXT NOT NULL,
            model TEXT NOT NULL,
            temperature REAL NOT NULL,
            max_turns INTEGER NOT NULL,
            timeout_seconds INTEGER NOT NULL,
            origin_project TEXT,
            origin_domain TEXT NOT NULL,
            origin_tech_stack TEXT NOT NULL,
            total_invocations INTEGER NOT NULL DEFAULT 0,
            success_rate REAL NOT NULL DEFAULT 0.0,
            avg_quality_score REAL NOT NULL DEFAULT 0.0,
            avg_cost_per_invocation REAL NOT NULL DEFAULT 0.0,
            ideas_merged_count INTEGER NOT NULL DEFAULT 0,
            status TEXT NOT NULL,
            created_at TEXT NOT NULL,
            last_invoked_at TEXT
        );
        CREATE INDEX idx_agents_role ON agents(role);
        CREATE INDEX idx_agents_status ON agents(status);
        CREATE INDEX idx_agents_parent ON agents(parent_id);

        CREATE VIRTUAL TABLE agents_fts USING fts5(
            name,
            system_prompt,
            content='agents',
            content_rowid='rowid'
        );

        CREATE TRIGGER agents_ai AFTER INSERT ON agents BEGIN
            INSERT INTO agents_fts(rowid, name, system_prompt)
            VALUES (new.rowid, new.name, new.system_prompt);
        END;
        CREATE TRIGGER agents_ad AFTER DELETE ON agents BEGIN
            INSERT INTO agents_fts(agents_fts, rowid, name, system_prompt)
            VALUES ('delete', old.rowid, old.name, old.system_prompt);
        END;
        CREATE TRIGGER agents_au AFTER UPDATE ON agents BEGIN
            INSERT INTO agents_fts(agents_fts, rowid, name, system_prompt)
            VALUES ('delete', old.rowid, old.name, old.system_prompt);
            INSERT INTO agents_fts(rowid, name, system_prompt)
            VALUES (new.rowid, new.name, new.system_prompt);
        END;

        CREATE TABLE agent_metrics (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            agent_id TEXT NOT NULL REFERENCES agents(id),
            success INTEGER NOT NULL,
            quality_score REAL NOT NULL,
            cost_usd REAL NOT NULL,
            created_at TEXT NOT NULL
        );
        CREATE INDEX idx_metrics_agent ON agent_metrics(agent_id);"
    )])
}

pub struct Registry {
    conn: Connection,
}

impl Registry {
    pub fn open(path: &std::path::Path) -> RegistryResult<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")?;
        let mut reg = Self { conn };
        migrations().to_latest(&mut reg.conn)?;
        Ok(reg)
    }

    pub fn open_in_memory() -> RegistryResult<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch("PRAGMA foreign_keys=ON;")?;
        let mut reg = Self { conn };
        migrations().to_latest(&mut reg.conn)?;
        Ok(reg)
    }

    pub fn register_agent(&self, agent: &AgentDefinition) -> RegistryResult<()> {
        self.conn.execute(
            "INSERT INTO agents (
                id, name, generation, parent_id, role, system_prompt, tool_set, model,
                temperature, max_turns, timeout_seconds, origin_project, origin_domain,
                origin_tech_stack, total_invocations, success_rate, avg_quality_score,
                avg_cost_per_invocation, ideas_merged_count, status, created_at, last_invoked_at
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13,
                ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22
            )",
            params![
                agent.id.as_str(),
                agent.name,
                agent.generation,
                agent.parent_id.map(|p| p.as_str()),
                serde_json::to_string(&agent.role)?,
                agent.system_prompt,
                serde_json::to_string(&agent.tool_set)?,
                agent.model,
                agent.temperature,
                agent.max_turns,
                agent.timeout_seconds,
                agent.origin_project,
                serde_json::to_string(&agent.origin_domain)?,
                serde_json::to_string(&agent.origin_tech_stack)?,
                agent.total_invocations,
                agent.success_rate,
                agent.avg_quality_score,
                agent.avg_cost_per_invocation,
                agent.ideas_merged_count,
                serde_json::to_string(&agent.status)?,
                agent.created_at.to_rfc3339(),
                agent.last_invoked_at.map(|dt| dt.to_rfc3339()),
            ],
        )?;
        Ok(())
    }

    pub fn get_agent(&self, id: &AgentId) -> RegistryResult<Option<AgentDefinition>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, generation, parent_id, role, system_prompt, tool_set, model,
                    temperature, max_turns, timeout_seconds, origin_project, origin_domain,
                    origin_tech_stack, total_invocations, success_rate, avg_quality_score,
                    avg_cost_per_invocation, ideas_merged_count, status, created_at, last_invoked_at
             FROM agents WHERE id = ?1",
        )?;
        let mut rows = stmt.query(params![id.as_str()])?;
        match rows.next()? {
            Some(row) => Ok(Some(Self::row_to_agent(row)?)),
            None => Ok(None),
        }
    }

    pub fn list_all_agents(&self) -> RegistryResult<Vec<AgentDefinition>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, generation, parent_id, role, system_prompt, tool_set, model,
                    temperature, max_turns, timeout_seconds, origin_project, origin_domain,
                    origin_tech_stack, total_invocations, success_rate, avg_quality_score,
                    avg_cost_per_invocation, ideas_merged_count, status, created_at, last_invoked_at
             FROM agents ORDER BY created_at",
        )?;
        let rows = stmt.query_map([], |row| {
            Self::row_to_agent(row)
                .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
        })?;
        let mut agents = Vec::new();
        for row in rows {
            agents.push(row?);
        }
        Ok(agents)
    }

    pub fn list_agents_by_role(&self, role: AgentRole) -> RegistryResult<Vec<AgentDefinition>> {
        let role_str = serde_json::to_string(&role)?;
        let mut stmt = self.conn.prepare(
            "SELECT id, name, generation, parent_id, role, system_prompt, tool_set, model,
                    temperature, max_turns, timeout_seconds, origin_project, origin_domain,
                    origin_tech_stack, total_invocations, success_rate, avg_quality_score,
                    avg_cost_per_invocation, ideas_merged_count, status, created_at, last_invoked_at
             FROM agents WHERE role = ?1 ORDER BY created_at",
        )?;
        let rows = stmt.query_map(params![role_str], |row| {
            Self::row_to_agent(row)
                .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
        })?;
        let mut agents = Vec::new();
        for row in rows {
            agents.push(row?);
        }
        Ok(agents)
    }

    pub fn update_metrics(
        &self,
        id: &AgentId,
        success: bool,
        quality: f32,
        cost: f64,
    ) -> RegistryResult<()> {
        let id_str = id.as_str();

        // Insert metrics record
        self.conn.execute(
            "INSERT INTO agent_metrics (agent_id, success, quality_score, cost_usd, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                id_str,
                success as i32,
                quality,
                cost,
                chrono::Utc::now().to_rfc3339(),
            ],
        )?;

        // Update aggregate stats on the agent
        self.conn.execute(
            "UPDATE agents SET
                total_invocations = total_invocations + 1,
                success_rate = (
                    SELECT CAST(SUM(success) AS REAL) / COUNT(*)
                    FROM agent_metrics WHERE agent_id = ?1
                ),
                avg_quality_score = (
                    SELECT AVG(quality_score)
                    FROM agent_metrics WHERE agent_id = ?1
                ),
                avg_cost_per_invocation = (
                    SELECT AVG(cost_usd)
                    FROM agent_metrics WHERE agent_id = ?1
                ),
                last_invoked_at = ?2
             WHERE id = ?1",
            params![id_str, chrono::Utc::now().to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn retire_agent(&self, id: &AgentId) -> RegistryResult<()> {
        let status_str = serde_json::to_string(&AgentStatus::Retired)?;
        self.conn.execute(
            "UPDATE agents SET status = ?1 WHERE id = ?2",
            params![status_str, id.as_str()],
        )?;
        Ok(())
    }

    pub fn get_lineage(&self, id: &AgentId) -> RegistryResult<Vec<AgentDefinition>> {
        let mut stmt = self.conn.prepare(
            "WITH RECURSIVE ancestors(id) AS (
                SELECT id FROM agents WHERE id = ?1
                UNION ALL
                SELECT a.parent_id FROM agents a
                    JOIN ancestors anc ON a.id = anc.id
                WHERE a.parent_id IS NOT NULL
            )
            SELECT ag.id, ag.name, ag.generation, ag.parent_id, ag.role, ag.system_prompt,
                   ag.tool_set, ag.model, ag.temperature, ag.max_turns, ag.timeout_seconds,
                   ag.origin_project, ag.origin_domain, ag.origin_tech_stack,
                   ag.total_invocations, ag.success_rate, ag.avg_quality_score,
                   ag.avg_cost_per_invocation, ag.ideas_merged_count, ag.status,
                   ag.created_at, ag.last_invoked_at
            FROM agents ag
            JOIN ancestors anc ON ag.id = anc.id
            ORDER BY ag.generation DESC",
        )?;
        let rows = stmt.query_map(params![id.as_str()], |row| {
            Self::row_to_agent(row)
                .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
        })?;
        let mut agents = Vec::new();
        for row in rows {
            agents.push(row?);
        }
        Ok(agents)
    }

    pub fn search_agents(&self, query: &str) -> RegistryResult<Vec<AgentDefinition>> {
        let mut stmt = self.conn.prepare(
            "SELECT ag.id, ag.name, ag.generation, ag.parent_id, ag.role, ag.system_prompt,
                    ag.tool_set, ag.model, ag.temperature, ag.max_turns, ag.timeout_seconds,
                    ag.origin_project, ag.origin_domain, ag.origin_tech_stack,
                    ag.total_invocations, ag.success_rate, ag.avg_quality_score,
                    ag.avg_cost_per_invocation, ag.ideas_merged_count, ag.status,
                    ag.created_at, ag.last_invoked_at
             FROM agents ag
             JOIN agents_fts fts ON ag.rowid = fts.rowid
             WHERE agents_fts MATCH ?1
             ORDER BY rank",
        )?;
        let rows = stmt.query_map(params![query], |row| {
            Self::row_to_agent(row)
                .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
        })?;
        let mut agents = Vec::new();
        for row in rows {
            agents.push(row?);
        }
        Ok(agents)
    }

    pub fn top_performers(
        &self,
        role: AgentRole,
        limit: usize,
    ) -> RegistryResult<Vec<AgentDefinition>> {
        let role_str = serde_json::to_string(&role)?;
        let status_str = serde_json::to_string(&AgentStatus::Active)?;
        let mut stmt = self.conn.prepare(
            "SELECT id, name, generation, parent_id, role, system_prompt, tool_set, model,
                    temperature, max_turns, timeout_seconds, origin_project, origin_domain,
                    origin_tech_stack, total_invocations, success_rate, avg_quality_score,
                    avg_cost_per_invocation, ideas_merged_count, status, created_at, last_invoked_at
             FROM agents
             WHERE role = ?1 AND status = ?2
             ORDER BY success_rate DESC
             LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![role_str, status_str, limit as i64], |row| {
            Self::row_to_agent(row)
                .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
        })?;
        let mut agents = Vec::new();
        for row in rows {
            agents.push(row?);
        }
        Ok(agents)
    }

    pub fn export_agent(&self, id: &AgentId) -> RegistryResult<String> {
        let agent = self
            .get_agent(id)?
            .ok_or_else(|| RegistryError::NotFound(format!("Agent {id} not found")))?;
        Ok(serde_json::to_string_pretty(&agent)?)
    }

    pub fn import_agent(&self, json: &str) -> RegistryResult<AgentId> {
        let agent: AgentDefinition = serde_json::from_str(json)?;
        let id = agent.id;
        self.register_agent(&agent)?;
        Ok(id)
    }

    fn row_to_agent(row: &rusqlite::Row) -> RegistryResult<AgentDefinition> {
        let id_str: String = row.get(0)?;
        let parent_str: Option<String> = row.get(3)?;
        let role_str: String = row.get(4)?;
        let tool_set_str: String = row.get(6)?;
        let origin_domain_str: String = row.get(12)?;
        let origin_tech_str: String = row.get(13)?;
        let status_str: String = row.get(19)?;
        let created_str: String = row.get(20)?;
        let invoked_str: Option<String> = row.get(21)?;

        Ok(AgentDefinition {
            id: serde_json::from_str(&format!("\"{id_str}\""))?,
            name: row.get(1)?,
            generation: row.get(2)?,
            parent_id: parent_str
                .map(|s| serde_json::from_str(&format!("\"{s}\"")))
                .transpose()?,
            role: serde_json::from_str(&role_str)?,
            system_prompt: row.get(5)?,
            tool_set: serde_json::from_str(&tool_set_str)?,
            model: row.get(7)?,
            temperature: row.get(8)?,
            max_turns: row.get(9)?,
            timeout_seconds: row.get(10)?,
            origin_project: row.get(11)?,
            origin_domain: serde_json::from_str(&origin_domain_str)?,
            origin_tech_stack: serde_json::from_str(&origin_tech_str)?,
            total_invocations: row.get(14)?,
            success_rate: row.get(15)?,
            avg_quality_score: row.get(16)?,
            avg_cost_per_invocation: row.get(17)?,
            ideas_merged_count: row.get(18)?,
            status: serde_json::from_str(&status_str)?,
            created_at: chrono::DateTime::parse_from_rfc3339(&created_str)
                .map(|dt| dt.with_timezone(&chrono::Utc))
                .map_err(|e| RegistryError::NotFound(e.to_string()))?,
            last_invoked_at: invoked_str
                .map(|s| {
                    chrono::DateTime::parse_from_rfc3339(&s)
                        .map(|dt| dt.with_timezone(&chrono::Utc))
                        .map_err(|e| RegistryError::NotFound(e.to_string()))
                })
                .transpose()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_registry() -> Registry {
        Registry::open_in_memory().unwrap()
    }

    fn seed_agent(name: &str, role: AgentRole) -> AgentDefinition {
        AgentDefinition {
            id: AgentId::new(),
            name: name.to_string(),
            generation: 0,
            parent_id: None,
            role,
            system_prompt: format!("You are a {name}."),
            tool_set: vec!["file_read".to_string()],
            model: "claude-opus-4-5-20250929".to_string(),
            temperature: 0.7,
            max_turns: 50,
            timeout_seconds: 1800,
            origin_project: None,
            origin_domain: vec![],
            origin_tech_stack: vec![],
            total_invocations: 0,
            success_rate: 0.0,
            avg_quality_score: 0.0,
            avg_cost_per_invocation: 0.0,
            ideas_merged_count: 0,
            status: AgentStatus::Active,
            created_at: chrono::Utc::now(),
            last_invoked_at: None,
        }
    }

    #[test]
    fn test_register_and_get_agent() {
        let reg = test_registry();
        let agent = seed_agent("optimizer", AgentRole::Ideation);
        let id = agent.id;
        reg.register_agent(&agent).unwrap();
        let fetched = reg.get_agent(&id).unwrap().unwrap();
        assert_eq!(fetched.name, "optimizer");
    }

    #[test]
    fn test_list_agents_by_role() {
        let reg = test_registry();
        reg.register_agent(&seed_agent("a", AgentRole::Ideation))
            .unwrap();
        reg.register_agent(&seed_agent("b", AgentRole::Ideation))
            .unwrap();
        reg.register_agent(&seed_agent("c", AgentRole::Discovery))
            .unwrap();
        let ideation = reg.list_agents_by_role(AgentRole::Ideation).unwrap();
        assert_eq!(ideation.len(), 2);
    }

    #[test]
    fn test_lineage_tracking() {
        let reg = test_registry();
        let parent = seed_agent("parent", AgentRole::Ideation);
        let parent_id = parent.id;
        reg.register_agent(&parent).unwrap();

        let mut child = seed_agent("child", AgentRole::Ideation);
        child.parent_id = Some(parent_id);
        child.generation = 1;
        let child_id = child.id;
        reg.register_agent(&child).unwrap();

        let lineage = reg.get_lineage(&child_id).unwrap();
        assert_eq!(lineage.len(), 2); // child + parent
        assert_eq!(lineage[0].id, child_id);
        assert_eq!(lineage[1].id, parent_id);
    }

    #[test]
    fn test_search_agents() {
        let reg = test_registry();
        let mut agent = seed_agent("Performance Optimizer", AgentRole::Ideation);
        agent.system_prompt = "Focus on reducing latency and memory usage.".to_string();
        reg.register_agent(&agent).unwrap();

        let results = reg.search_agents("latency").unwrap();
        assert_eq!(results.len(), 1);
    }

    #[test]
    fn test_top_performers() {
        let reg = test_registry();
        for i in 0..5 {
            let mut agent = seed_agent(&format!("agent-{i}"), AgentRole::Ideation);
            agent.success_rate = i as f32 * 0.2;
            agent.total_invocations = 10;
            reg.register_agent(&agent).unwrap();
        }
        let top = reg.top_performers(AgentRole::Ideation, 3).unwrap();
        assert_eq!(top.len(), 3);
        assert!(top[0].success_rate >= top[1].success_rate);
    }

    #[test]
    fn test_retire_agent() {
        let reg = test_registry();
        let agent = seed_agent("old", AgentRole::Ideation);
        let id = agent.id;
        reg.register_agent(&agent).unwrap();
        reg.retire_agent(&id).unwrap();
        let fetched = reg.get_agent(&id).unwrap().unwrap();
        assert_eq!(fetched.status, AgentStatus::Retired);
    }
}
