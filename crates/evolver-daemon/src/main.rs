use clap::{Parser, Subcommand};

#[derive(Parser, Debug)]
#[command(name = "evolver", version, about = "Autonomous project evolution system")]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,

    /// Daemon port
    #[arg(long, default_value = "3742")]
    port: u16,

    /// Project directory
    #[arg(long, default_value = ".")]
    project: String,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Start the daemon and run evolution
    Run {
        /// Number of generations (0 = unlimited)
        #[arg(long, default_value = "1")]
        generations: u32,
        /// Anthropic API key (or ANTHROPIC_API_KEY env)
        #[arg(long, env = "ANTHROPIC_API_KEY")]
        api_key: Option<String>,
    },
    /// Stop a running evolution
    Stop,
    /// Pause evolution
    Pause,
    /// Resume evolution
    Resume,
    /// Show current status
    Status,
    /// List ideas from the current/last run
    Ideas,
    /// Start the TUI
    Tui,
    /// Show registry agents
    Registry {
        #[command(subcommand)]
        action: Option<RegistryCommands>,
    },
    /// Generate history report
    History {
        #[arg(long, default_value = "md")]
        format: String,
    },
    /// Initialize evolver for a project
    Init,
}

#[derive(Subcommand, Debug)]
enum RegistryCommands {
    /// List all agents
    List,
    /// Search agents
    Search { query: String },
    /// Show agent lineage
    Lineage { agent_id: String },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let daemon_url = format!("http://127.0.0.1:{}", cli.port);

    match cli.command {
        Some(Commands::Run {
            generations,
            api_key: _,
        }) => {
            println!("Starting evolver daemon on port {}...", cli.port);
            println!("Project: {}", cli.project);
            println!(
                "Generations: {}",
                if generations == 0 {
                    "unlimited".to_string()
                } else {
                    generations.to_string()
                }
            );
            // TODO: Initialize and start daemon + orchestrator
            println!(
                "Daemon startup not yet wired. Use HTTP API at {}",
                daemon_url
            );
        }
        Some(Commands::Status) => {
            let client = reqwest::Client::new();
            match client.get(format!("{}/status", daemon_url)).send().await {
                Ok(resp) => println!("{}", resp.text().await?),
                Err(e) => eprintln!("Could not connect to daemon: {}", e),
            }
        }
        Some(Commands::Stop) => {
            let client = reqwest::Client::new();
            match client.post(format!("{}/stop", daemon_url)).send().await {
                Ok(_) => println!("Stop signal sent"),
                Err(e) => eprintln!("Could not connect to daemon: {}", e),
            }
        }
        Some(Commands::Pause) => {
            let client = reqwest::Client::new();
            match client.post(format!("{}/pause", daemon_url)).send().await {
                Ok(_) => println!("Pause signal sent"),
                Err(e) => eprintln!("Could not connect to daemon: {}", e),
            }
        }
        Some(Commands::Resume) => {
            let client = reqwest::Client::new();
            match client.post(format!("{}/resume", daemon_url)).send().await {
                Ok(_) => println!("Resume signal sent"),
                Err(e) => eprintln!("Could not connect to daemon: {}", e),
            }
        }
        Some(Commands::Ideas) => {
            let client = reqwest::Client::new();
            match client.get(format!("{}/ideas", daemon_url)).send().await {
                Ok(resp) => println!("{}", resp.text().await?),
                Err(e) => eprintln!("Could not connect to daemon: {}", e),
            }
        }
        Some(Commands::Tui) => {
            println!("TUI not yet implemented");
        }
        Some(Commands::Registry { action }) => match action {
            Some(RegistryCommands::List) => {
                let client = reqwest::Client::new();
                match client
                    .get(format!("{}/registry/agents", daemon_url))
                    .send()
                    .await
                {
                    Ok(resp) => println!("{}", resp.text().await?),
                    Err(e) => eprintln!("Could not connect to daemon: {}", e),
                }
            }
            Some(RegistryCommands::Search { query }) => {
                let client = reqwest::Client::new();
                match client
                    .get(format!("{}/registry/search?q={}", daemon_url, query))
                    .send()
                    .await
                {
                    Ok(resp) => println!("{}", resp.text().await?),
                    Err(e) => eprintln!("Could not connect to daemon: {}", e),
                }
            }
            Some(RegistryCommands::Lineage { agent_id }) => {
                let client = reqwest::Client::new();
                match client
                    .get(format!("{}/registry/lineage/{}", daemon_url, agent_id))
                    .send()
                    .await
                {
                    Ok(resp) => println!("{}", resp.text().await?),
                    Err(e) => eprintln!("Could not connect to daemon: {}", e),
                }
            }
            None => {
                let client = reqwest::Client::new();
                match client
                    .get(format!("{}/registry/agents", daemon_url))
                    .send()
                    .await
                {
                    Ok(resp) => println!("{}", resp.text().await?),
                    Err(e) => eprintln!("Could not connect to daemon: {}", e),
                }
            }
        },
        Some(Commands::History { format }) => {
            let client = reqwest::Client::new();
            match client
                .get(format!("{}/history?format={}", daemon_url, format))
                .send()
                .await
            {
                Ok(resp) => println!("{}", resp.text().await?),
                Err(e) => eprintln!("Could not connect to daemon: {}", e),
            }
        }
        Some(Commands::Init) => {
            let project_path = std::path::Path::new(&cli.project).canonicalize()
                .unwrap_or_else(|_| std::path::PathBuf::from(&cli.project));

            let evolver_dir = project_path.join(".evolver");
            if evolver_dir.exists() {
                eprintln!("Already initialized: {} exists", evolver_dir.display());
                std::process::exit(1);
            }

            // Create .evolver/ directory
            std::fs::create_dir_all(&evolver_dir)?;

            // Write default config
            let config = evolver_core::config::EvolverConfig::default();
            let config_path = evolver_core::config::EvolverConfig::project_config_path(&project_path);
            config.save(&config_path).map_err(|e| anyhow::anyhow!("{}", e))?;
            println!("Created {}", config_path.display());

            // Create empty database
            let db_path = evolver_core::config::EvolverConfig::project_db_path(&project_path);
            let _db = evolver_core::db::ProjectDb::open(&db_path)?;
            println!("Created {}", db_path.display());

            // Create global registry if it doesn't exist
            let registry_path = evolver_core::config::EvolverConfig::global_registry_path();
            if !registry_path.exists() {
                if let Some(parent) = registry_path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let registry = evolver_registry::registry::Registry::open(&registry_path)?;
                evolver_registry::seeds::bootstrap_registry(&registry)?;
                println!("Created global registry at {}", registry_path.display());
            }

            println!("\nInitialized evolver for: {}", project_path.display());
            println!("Tip: Add '.evolver/' to your .gitignore");
        }
        None => {
            println!("evolver v0.2.0 - Autonomous project evolution");
            println!("Run `evolver --help` for usage");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn test_cli_parse_run() {
        let cli = Cli::try_parse_from(["evolver", "run", "--generations", "5"]).unwrap();
        match cli.command {
            Some(Commands::Run {
                generations,
                api_key,
            }) => {
                assert_eq!(generations, 5);
                assert!(api_key.is_none());
            }
            _ => panic!("Expected Run command"),
        }
    }

    #[test]
    fn test_cli_parse_status() {
        let cli = Cli::try_parse_from(["evolver", "status"]).unwrap();
        assert!(matches!(cli.command, Some(Commands::Status)));
    }

    #[test]
    fn test_cli_parse_init() {
        let cli = Cli::try_parse_from(["evolver", "init"]).unwrap();
        assert!(matches!(cli.command, Some(Commands::Init)));
    }

    #[test]
    fn test_cli_parse_init_with_project() {
        let cli = Cli::try_parse_from(["evolver", "--project", "/tmp/test", "init"]).unwrap();
        assert!(matches!(cli.command, Some(Commands::Init)));
        assert_eq!(cli.project, "/tmp/test");
    }

    #[test]
    fn test_cli_parse_default_port() {
        let cli = Cli::try_parse_from(["evolver", "status"]).unwrap();
        assert_eq!(cli.port, 3742);
    }

    #[test]
    fn test_cli_parse_custom_port() {
        let cli = Cli::try_parse_from(["evolver", "--port", "8080", "status"]).unwrap();
        assert_eq!(cli.port, 8080);
        assert!(matches!(cli.command, Some(Commands::Status)));
    }
}
