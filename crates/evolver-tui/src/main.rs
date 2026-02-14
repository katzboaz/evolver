/// Default daemon URL when none is provided via CLI.
const DEFAULT_DAEMON_URL: &str = "http://127.0.0.1:3742";

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Parse daemon URL from first CLI arg, or use the default.
    let daemon_url = std::env::args()
        .nth(1)
        .unwrap_or_else(|| DEFAULT_DAEMON_URL.to_string());

    evolver_tui::run(&daemon_url).await
}
