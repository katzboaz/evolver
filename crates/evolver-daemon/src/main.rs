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
    // Initialize tracing from RUST_LOG env var (e.g. RUST_LOG=debug)
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_target(true)
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();
    let daemon_url = format!("http://127.0.0.1:{}", cli.port);

    match cli.command {
        Some(Commands::Run {
            generations,
            api_key,
        }) => {
            // Resolve API key
            let api_key = api_key
                .or_else(|| std::env::var("ANTHROPIC_API_KEY").ok())
                .expect("ANTHROPIC_API_KEY required (via --api-key or env)");

            let project_path = std::path::Path::new(&cli.project).canonicalize()
                .unwrap_or_else(|_| std::path::PathBuf::from(&cli.project));

            let project_name = project_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("unknown")
                .to_string();

            // Load config
            let config_path = evolver_core::config::EvolverConfig::project_config_path(&project_path);
            let mut config = evolver_core::config::EvolverConfig::load_or_default(&config_path);
            if generations > 0 {
                config.general.max_generations = generations;
            }

            // Open databases (two separate connections for orchestrator and HTTP server)
            let db_path = evolver_core::config::EvolverConfig::project_db_path(&project_path);
            if !db_path.exists() {
                eprintln!("Project not initialized. Run `evolver init` first.");
                std::process::exit(1);
            }
            let orch_db = std::sync::Arc::new(std::sync::Mutex::new(
                evolver_core::db::ProjectDb::open(&db_path)?
            ));
            let server_db = std::sync::Arc::new(std::sync::Mutex::new(
                evolver_core::db::ProjectDb::open(&db_path)?
            ));

            // Open registry (two separate connections)
            let registry_path = evolver_core::config::EvolverConfig::global_registry_path();
            let orch_registry = std::sync::Arc::new(std::sync::Mutex::new(
                evolver_registry::registry::Registry::open(&registry_path)?
            ));
            let server_registry = std::sync::Arc::new(std::sync::Mutex::new(
                evolver_registry::registry::Registry::open(&registry_path)?
            ));

            // Git manager
            let git = std::sync::Arc::new(
                evolver_daemon::git::GitManager::new(&project_path)?
            );

            // Shared daemon state
            let state = std::sync::Arc::new(tokio::sync::RwLock::new(
                evolver_core::state::DaemonState {
                    started_at: Some(chrono::Utc::now()),
                    ..Default::default()
                }
            ));

            // Control channels
            let (ctrl_tx, ctrl_rx) = tokio::sync::watch::channel(
                evolver_daemon::orchestrator::ControlSignal::Run
            );
            let (evt_tx, _evt_rx) = tokio::sync::broadcast::channel(256);

            // API client
            let client = match evolver_agents::api::AnthropicClient::new(api_key) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("Invalid API key: {}", e);
                    std::process::exit(1);
                }
            };

            // Build orchestrator
            let mut orchestrator = evolver_daemon::orchestrator::Orchestrator::new(
                config.clone(),
                client,
                orch_db,
                orch_registry,
                git.clone(),
                state.clone(),
                ctrl_rx,
                evt_tx.clone(),
            );

            // Bind listener with auto-port fallback for default port
            let port = cli.port;
            let listener = match tokio::net::TcpListener::bind(format!("127.0.0.1:{}", port)).await {
                Ok(l) => l,
                Err(_) if port == 3742 => {
                    // Default port in use — find next available
                    let next = evolver_core::daemon_registry::next_available_port(port);
                    match tokio::net::TcpListener::bind(format!("127.0.0.1:{}", next)).await {
                        Ok(l) => {
                            println!("Port {} in use. Listening on port {} (auto-assigned)", port, next);
                            l
                        }
                        Err(e2) => {
                            eprintln!("Failed to bind port {}: {}", next, e2);
                            std::process::exit(1);
                        }
                    }
                }
                Err(e) => {
                    eprintln!("Failed to bind port {}: {}", port, e);
                    std::process::exit(1);
                }
            };
            let actual_port = listener.local_addr()?.port();

            // Register daemon in the global registry
            if let Err(e) = evolver_core::daemon_registry::register_daemon(
                &project_path.display().to_string(),
                &project_name,
                actual_port,
            ) {
                eprintln!("Warning: failed to register daemon: {}", e);
            }

            // Build HTTP server state
            let app_state = evolver_daemon::server::AppState {
                db: server_db,
                registry: server_registry,
                config: std::sync::Arc::new(config.clone()),
                state: state.clone(),
                control_tx: ctrl_tx,
                event_tx: evt_tx,
                project_name: project_name.clone(),
                project_path: project_path.display().to_string(),
                port: actual_port,
                git: git.clone(),
            };

            let router = evolver_daemon::server::router(app_state);

            println!("Starting evolver daemon on port {}...", actual_port);
            println!("Project: {}", project_path.display());
            println!("Generations: {}", if config.general.max_generations == 0 {
                "unlimited".to_string()
            } else {
                config.general.max_generations.to_string()
            });
            println!("HTTP API: http://127.0.0.1:{}", actual_port);

            // Spawn orchestrator in background
            let orch_handle = tokio::spawn(async move {
                if let Err(e) = orchestrator.run().await {
                    eprintln!("Orchestrator error: {}", e);
                }
                println!("Evolution complete.");
            });

            // Spawn HTTP server in background
            let server_handle = tokio::spawn(async move {
                if let Err(e) = axum::serve(listener, router).await {
                    eprintln!("Server error: {}", e);
                }
            });

            // Launch TUI — blocks until the user quits (q/Esc)
            let tui_url = format!("http://127.0.0.1:{}", actual_port);
            if let Err(e) = evolver_tui::run(&tui_url).await {
                eprintln!("TUI error: {}", e);
            }

            // TUI exited — unregister and shut down
            let _ = evolver_core::daemon_registry::unregister_daemon(actual_port);
            server_handle.abort();
            orch_handle.abort();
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
            evolver_tui::run(&daemon_url).await?;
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
            // Try daemon first
            let client = reqwest::Client::new();
            match client
                .get(format!("{}/history?format={}", daemon_url, format))
                .send()
                .await
            {
                Ok(resp) => println!("{}", resp.text().await?),
                Err(_) => {
                    // Daemon not running -- generate offline report from DB
                    let project_path = std::path::Path::new(&cli.project)
                        .canonicalize()
                        .unwrap_or_else(|_| std::path::PathBuf::from(&cli.project));
                    let db_path =
                        evolver_core::config::EvolverConfig::project_db_path(&project_path);
                    if !db_path.exists() {
                        eprintln!("Project not initialized. Run `evolver init` first.");
                        std::process::exit(1);
                    }

                    eprintln!("Daemon not running. Showing basic stats from database...");
                    let db = evolver_core::db::ProjectDb::open(&db_path)?;
                    let report =
                        evolver_daemon::history::generate_basic_stats(&db, &format);
                    println!("{}", report);
                }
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
                let _ = api_key; // may be Some if ANTHROPIC_API_KEY is in env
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

    #[test]
    fn test_cli_parse_history_default_format() {
        let cli = Cli::try_parse_from(["evolver", "history"]).unwrap();
        match cli.command {
            Some(Commands::History { format }) => {
                assert_eq!(format, "md");
            }
            _ => panic!("Expected History command"),
        }
    }

    #[test]
    fn test_cli_parse_history_custom_format() {
        let cli = Cli::try_parse_from(["evolver", "history", "--format", "html"]).unwrap();
        match cli.command {
            Some(Commands::History { format }) => {
                assert_eq!(format, "html");
            }
            _ => panic!("Expected History command"),
        }
    }
}
