# evolver

**Autonomous project evolution powered by AI agents.**

evolver is a Rust CLI that continuously improves any software project. Point it at a git repository, and it runs an AI-driven feedback loop: analyze the codebase, generate improvement ideas, implement them in isolated git worktrees, test and evaluate the results, merge the good ones, and evolve the AI agents themselves based on what worked.

## Quick Start

```bash
# Build
cargo build --release

# Initialize evolver in your project
cd /path/to/your/project
evolver init

# Run evolution (requires Anthropic API key)
ANTHROPIC_API_KEY=sk-... evolver run --generations 5
```

This launches the daemon, orchestrator, and an interactive TUI — all in one process.

## How It Works

Each generation runs a 10-phase pipeline:

```
┌─────────────────────────────────────────────────────────────────┐
│                        GENERATION LOOP                          │
├─────────────────────────────────────────────────────────────────┤
│                                                                 │
│  1. Discovery ──────┐                                           │
│                     ├── Concurrent analysis                     │
│  2. Failure Mining ─┘                                           │
│                                                                 │
│  3. Research ─────────── External knowledge gathering            │
│                                                                 │
│  4. Ideation ─────────── N agents propose ideas concurrently    │
│                                                                 │
│  5. Allocation ───────── Explore/exploit split (adaptive)       │
│                                                                 │
│  6. Execution ────────── Workers implement in git worktrees     │
│                                                                 │
│  7. Validation ───────── Integration tests + chaos testing      │
│                                                                 │
│  8. Evaluation ───────── Simulated user scoring pyramid          │
│                                                                 │
│  9. Review ───────────── Auto-merge or manual approval queue    │
│                                                                 │
│ 10. Agent Evolution ──── Score, retire bottom 30%, mutate top   │
│                                                                 │
└─────────────────────────────────────────────────────────────────┘
```

**Key principles:**
- Every implementation happens in an isolated git worktree — the main branch is never touched until review passes
- Ideas are split into **explore** (novel, risky) and **exploit** (safe, incremental) pools with an adaptive ratio
- Agents evolve: bottom performers are retired, top performers are mutated and reproduced
- Configurable budget caps prevent runaway API costs

## Architecture

```
evolver-rs/
├── crates/
│   ├── evolver-core       # Shared types, database, config, state
│   ├── evolver-agents     # Claude API client, agent loop engine, all agent implementations
│   ├── evolver-registry   # Global agent registry (SQLite + FTS5), evolution algorithm
│   ├── evolver-daemon     # CLI binary, HTTP/WS server, orchestrator, git worktree management
│   ├── evolver-tui        # Interactive terminal UI (ratatui)
│   └── evolver-web        # WASM browser component (thin API client)
```

The daemon is the single binary. When you run `evolver run`, it spawns:
1. **Orchestrator** — drives the generation loop
2. **HTTP/WS Server** — REST API + WebSocket event stream (axum)
3. **TUI** — full-screen terminal interface (ratatui)

## CLI Usage

```
evolver <COMMAND>

Commands:
  init                Initialize evolver for a project
  run                 Start the daemon and run evolution
  stop                Stop a running evolution
  pause               Pause evolution
  resume              Resume evolution
  status              Show current status
  ideas               List ideas from the current/last run
  tui                 Start the TUI (connect to running daemon)
  registry list       List all agents in the registry
  registry search     Search agents by keyword
  registry lineage    Show agent ancestry chain
  history             Generate history report (--format md|html)

Options:
  --port <PORT>       Daemon port [default: 3742]
  --project <PATH>    Project directory [default: .]
```

### Examples

```bash
# Run unlimited generations
evolver run --generations 0

# Run with a custom port
evolver --port 4000 run --generations 10

# Connect TUI to a running daemon
evolver --port 4000 tui

# Check status from CLI
evolver status

# Search the agent registry
evolver registry search "performance"

# Generate an HTML history report
evolver history --format html
```

## TUI

The interactive terminal UI provides 8 views for monitoring and steering evolution:

| Key | View | Description |
|-----|------|-------------|
| `1` | Dashboard | Phase display, active workers, cost tracking, activity log |
| `2` | Workers | Active workers with progress bars, idea titles, elapsed time |
| `3` | Ideas | Full idea list — adjust priority, delete, add new ideas, retry failed |
| `4` | Registry | Agent browser — role, generation, success rate, cost |
| `5` | History | Markdown history report from the project database |
| `6` | Failures | Past worker failures with error details |
| `7` | Research | Knowledge briefs from the research phase |
| `8` | Merge Queue | Manual merge approval — approve/reject ideas before they reach main |

**Navigation:** `j`/`k` scroll, `g`/`G` jump to top/bottom, `Tab`/`Shift+Tab` switch projects, `r`/`p`/`s` run/pause/stop, `?` help, `:` command mode.

**Multi-project:** The TUI discovers all running evolver daemons and lets you switch between them with Tab.

## Agents

### Structural Agents (built-in)

| Agent | Role |
|-------|------|
| **Discovery** | Scans the project to identify improvement axes |
| **Research** | Gathers external best practices and patterns |
| **Failure Analyst** | Extracts anti-patterns from past failures |
| **Allocation Controller** | Classifies ideas into explore/exploit pools (no LLM) |
| **Integration Tester** | Runs the test suite, detects regressions |
| **Chaos Tester** | Adversarial testing: fuzz, boundary, null, concurrency, state corruption |
| **Simulated User** | Evaluates changes on a 4-level pyramid: implementation, quality, usefulness, mission |

### Registry Agents (evolved)

10 seed agents are created on `evolver init`, then evolved each generation:

- Performance Optimizer
- Security Auditor
- Code Health Maintainer
- UX Simplifier
- Test Coverage Improver
- Documentation Enhancer
- Error Handling Hardener
- API Ergonomics Reviewer
- Dependency Modernizer
- Lateral Thinker

Each generation, agents are scored (quality 40%, success rate 40%, cost efficiency 20%). The bottom 30% are retired and top performers are mutated (prompt tweaks, parameter adjustments, or tool changes).

## HTTP API

The daemon exposes a REST API on port 3742 (auto-fallback if in use):

| Method | Path | Description |
|--------|------|-------------|
| `POST` | `/run`, `/stop`, `/pause`, `/resume` | Control signals |
| `GET` | `/status`, `/info` | Daemon status and project info |
| `GET/POST` | `/ideas` | List or add ideas |
| `POST` | `/ideas/{id}/priority` | Set idea priority |
| `POST` | `/ideas/{id}/retry` | Retry a failed idea |
| `GET/PUT` | `/steering` | Read/write axis priority weights |
| `GET/PUT` | `/merge-mode` | Toggle auto/manual merge |
| `POST` | `/merge-queue/{id}/approve` | Approve a pending merge |
| `POST` | `/merge-queue/{id}/reject` | Reject a pending merge |
| `GET` | `/registry/agents` | List agents |
| `GET` | `/registry/search?q=...` | Full-text search agents |
| `GET` | `/registry/lineage/{id}` | Agent ancestry chain |
| `GET` | `/history?format=md\|html` | History report |
| `GET` | `/failures` | Failure records |
| `GET` | `/ws` | WebSocket event stream |

## Configuration

After `evolver init`, edit `.evolver/config.toml`:

```toml
[general]
concurrency = 4                    # parallel workers
max_generations = 1                # 0 = unlimited
model = "claude-sonnet-4-5-20250929"
worker_timeout_minutes = 30

[budget]
max_cost_per_generation = 5.0      # USD cap per generation
explore_exploit_ratio = [70, 30]   # % explore vs exploit
adaptive_ratio = true              # auto-adjust based on results

[phases]
discovery_frequency = 3            # run discovery every N generations
research_frequency = 5             # run research every N generations
research_on_plateau = true         # trigger research when progress stalls

[validation]
require_integration_tests = true
require_chaos_tests = true
require_simulated_users = true
chaos_test_timeout = 300           # seconds
```

## Storage

| Path | Contents |
|------|----------|
| `.evolver/config.toml` | Per-project configuration |
| `.evolver/evolver.db` | Per-project SQLite database (ideas, generations, worker runs, scores) |
| `~/.evolver/registry.db` | Global agent registry shared across projects |
| `~/.evolver/daemons.json` | Active daemon discovery (supports up to 58 concurrent daemons) |

## Requirements

- **Rust** toolchain (edition 2021)
- **Anthropic API key** — set `ANTHROPIC_API_KEY` env var or pass `--api-key`
- **Git repository** — evolver uses git worktrees for isolated execution
- No other runtime dependencies (SQLite is statically bundled)

## License

MIT
