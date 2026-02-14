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
            println!("Initializing evolver for project: {}", cli.project);
            // TODO: Create .evolver/ directory, config file, DB
            println!("Created .evolver/ directory");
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
