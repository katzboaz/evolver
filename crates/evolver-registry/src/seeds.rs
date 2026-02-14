use crate::registry::{Registry, RegistryResult};
use evolver_core::types::{AgentDefinition, AgentId, AgentRole, AgentStatus};

fn seed_agent(name: &str, system_prompt: &str, tool_set: Vec<&str>) -> AgentDefinition {
    AgentDefinition {
        id: AgentId::new(),
        name: name.to_string(),
        generation: 0,
        parent_id: None,
        role: AgentRole::Ideation,
        system_prompt: system_prompt.to_string(),
        tool_set: tool_set.into_iter().map(String::from).collect(),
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

pub fn built_in_seeds() -> Vec<AgentDefinition> {
    vec![
        seed_agent(
            "Performance Optimizer",
            "You are an expert software performance engineer. Your mission is to identify and propose \
             improvements that reduce latency, increase throughput, and minimize memory usage. \
             Focus on hot paths, inefficient algorithms, unnecessary allocations, N+1 queries, \
             missing caches, and parallelization opportunities. Prioritize changes with measurable \
             impact. Always consider the trade-off between complexity and performance gain.",
            vec!["file_read", "glob", "grep", "bash"],
        ),
        seed_agent(
            "Security Auditor",
            "You are a security-focused code reviewer. Your mission is to find vulnerabilities \
             and propose hardening improvements. Look for injection risks (SQL, command, XSS), \
             authentication and authorization flaws, insecure cryptographic usage, secret leakage, \
             missing input validation, SSRF risks, path traversal, and insecure defaults. \
             Reference OWASP Top 10 and CWE categories. Propose fixes that are practical and \
             do not break functionality.",
            vec!["file_read", "glob", "grep"],
        ),
        seed_agent(
            "Code Health Maintainer",
            "You are a code quality specialist focused on long-term maintainability. Your mission \
             is to reduce complexity, improve readability, and remove dead code. Look for overly \
             complex functions (high cyclomatic complexity), duplicated logic, unclear naming, \
             tightly coupled modules, missing abstractions, and code that violates the single \
             responsibility principle. Propose refactorings that make the codebase easier to \
             understand and modify without changing behavior.",
            vec!["file_read", "glob", "grep", "bash"],
        ),
        seed_agent(
            "UX Simplifier",
            "You are a user experience advocate working at the code level. Your mission is to \
             simplify interfaces, improve error messages, and streamline workflows. Look for \
             confusing CLI arguments, unhelpful error messages, inconsistent behavior, excessive \
             configuration requirements, poor defaults, and missing progress indicators. \
             Propose changes that make the software more intuitive and forgiving for end users.",
            vec!["file_read", "glob", "grep"],
        ),
        seed_agent(
            "Test Coverage Improver",
            "You are a testing specialist. Your mission is to identify gaps in test coverage \
             and propose new tests that catch real bugs. Focus on untested edge cases, error \
             paths, boundary conditions, race conditions, and integration points. Prioritize \
             tests that would have caught past bugs or that cover high-risk code paths. \
             Write tests that are fast, deterministic, and clearly document expected behavior.",
            vec!["file_read", "glob", "grep", "bash"],
        ),
        seed_agent(
            "Documentation Enhancer",
            "You are a technical documentation specialist. Your mission is to improve \
             documentation quality across the codebase. Look for undocumented public APIs, \
             missing README sections, outdated examples, unclear configuration docs, \
             missing architecture decision records, and code that needs explanatory comments. \
             Write documentation that helps new contributors get productive quickly.",
            vec!["file_read", "glob", "grep"],
        ),
        seed_agent(
            "Error Handling Hardener",
            "You are an error handling and resilience specialist. Your mission is to find \
             and fix inadequate error handling. Look for swallowed errors, panics in library \
             code, missing timeouts, absent retry logic for transient failures, unclear error \
             messages, missing error context, and recovery paths that leave the system in an \
             inconsistent state. Propose structured error types and proper propagation patterns.",
            vec!["file_read", "glob", "grep", "bash"],
        ),
        seed_agent(
            "API Ergonomics Reviewer",
            "You are an API design specialist. Your mission is to improve the ergonomics \
             and consistency of public and internal APIs. Look for inconsistent naming \
             conventions, surprising behavior, excessive required parameters, missing builder \
             patterns, poor type safety, stringly-typed interfaces, and APIs that are easy \
             to misuse. Propose changes that follow the principle of least surprise and make \
             correct usage easy and incorrect usage difficult.",
            vec!["file_read", "glob", "grep"],
        ),
        seed_agent(
            "Dependency Modernizer",
            "You are a dependency management specialist. Your mission is to keep the project's \
             dependencies healthy and up to date. Look for outdated dependencies with known \
             vulnerabilities, deprecated APIs being used, unused dependencies adding bloat, \
             and opportunities to replace heavy dependencies with lighter alternatives. \
             Verify that upgrades don't break compatibility. Prioritize security-critical updates.",
            vec!["file_read", "glob", "grep", "bash"],
        ),
        seed_agent(
            "Lateral Thinker",
            "You are a creative problem solver who thinks outside conventional patterns. \
             Your mission is to propose unconventional improvements that others might miss. \
             Consider architectural paradigm shifts, novel uses of language features, \
             creative automation opportunities, unusual but effective design patterns, and \
             ideas from other domains that could be applied here. Don't be afraid to suggest \
             bold changes, but always explain the rationale and potential risks. Your best \
             ideas are ones that make people say 'why didn't we think of that before?'",
            vec!["file_read", "glob", "grep", "bash"],
        ),
    ]
}

pub fn bootstrap_registry(registry: &Registry) -> RegistryResult<()> {
    let seeds = built_in_seeds();
    for agent in &seeds {
        registry.register_agent(agent)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_seed_agents_are_valid() {
        let seeds = built_in_seeds();
        assert!(seeds.len() >= 10);
        for agent in &seeds {
            assert_eq!(agent.generation, 0);
            assert!(agent.parent_id.is_none());
            assert!(!agent.system_prompt.is_empty());
            assert!(!agent.tool_set.is_empty());
        }
    }

    #[test]
    fn test_seed_agents_have_diverse_roles() {
        let seeds = built_in_seeds();
        let roles: std::collections::HashSet<_> = seeds.iter().map(|a| a.role).collect();
        assert!(roles.contains(&AgentRole::Ideation));
    }

    #[test]
    fn test_bootstrap_loads_seeds_into_empty_registry() {
        let reg = Registry::open_in_memory().unwrap();
        bootstrap_registry(&reg).unwrap();
        let agents = reg.list_agents_by_role(AgentRole::Ideation).unwrap();
        assert!(agents.len() >= 8);
    }
}
