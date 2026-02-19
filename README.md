# evolver

<p align="center">
  <img src="docs/evolver.png" alt="evolver — autonomous project evolution" width="700" />
</p>

### What happens when you let AI agents evolve your codebase — and then evolve themselves?

evolver is an autonomous evolution engine for software projects. You point it at a git repo, walk away, and come back to find your project improved — bugs fixed, performance optimized, test coverage expanded, architecture refined. Not by a single AI pass, but through **generations** of competing AI agents that propose, implement, test, evaluate, and merge improvements in a continuous loop.

The agents that produce good changes survive. The ones that don't are retired. The survivors mutate. Over time, the population specializes to *your* project.

This is [Evolution 3.0](https://eranshir.substack.com/) — not metaphorically, but mechanically.

> *"The decisive threshold isn't superintelligence — it's custody. When agents can earn, retain, and reinvest resources autonomously, evolution crosses from simulation into substrate."*

---

## What Actually Happens

```bash
ANTHROPIC_API_KEY=sk-... evolver run --generations 5
```

You'll see this:

```
┌─ evolver ─────────────────────── my-project ─── Gen 3/5 ──────┐
│                                                                 │
│  Phase: Executing        Workers: 4/4        Cost: $2.41       │
│                                                                 │
│  ▸ Fix N+1 query in user loader          [████████░░] Exploit  │
│  ▸ Add connection pool retry logic       [██████░░░░] Explore  │
│  ▸ Extract auth middleware               [████░░░░░░] Exploit  │
│  ▸ Fuzz test payment validation          [██░░░░░░░░] Explore  │
│                                                                 │
│  ✓ Gen 2: 4 merged, 1 failed, $1.87                           │
│  ✓ Gen 1: 3 merged, 2 failed, $1.54                           │
│                                                                 │
│  [1]Dashboard [2]Workers [3]Ideas [4]Registry ... [8]Merge     │
└─────────────────────────────────────────────────────────────────┘
```

Each generation runs a 10-phase pipeline:

| Phase | What Happens |
|-------|-------------|
| **Discover** | Agents scan the codebase, identify improvement axes |
| **Mine Failures** | Past failures become anti-patterns — the system learns from its mistakes |
| **Research** | External knowledge gathering: best practices, patterns, known solutions |
| **Ideate** | Multiple agents propose ideas concurrently, deduplicated by similarity |
| **Allocate** | Ideas split into **explore** (novel, risky) and **exploit** (safe, incremental) pools |
| **Execute** | Workers implement each idea in an isolated git worktree — main is never touched |
| **Validate** | Integration tests + adversarial chaos testing (fuzz, boundary, concurrency) |
| **Evaluate** | Simulated users score changes on implementation, quality, usefulness, and mission fit |
| **Review** | Auto-merge or manual approval queue — you decide the level of control |
| **Evolve** | Bottom 30% of agents retired. Top performers mutated and reproduced. |

**The last phase is what makes this different.** The agents that proposed the best ideas — the ones that actually got merged — are the ones that reproduce. Their prompts get tweaked, their parameters adjusted, their tool configurations reshuffled. Over generations, you get a population of agents that are increasingly good at improving *your specific project*.

This is partially [Lamarckian](https://en.wikipedia.org/wiki/Lamarckism): acquired improvements transmit directly to the next generation through structured knowledge, not blind mutation. One generation's hard-learned lessons become the next generation's starting conditions.

---

## See It In Action: Calculator App

We pointed evolver at a bare-bones HTML/JS calculator and let it run. **19 autonomous cycles, 27 commits, 9 merged ideas, ~$7.70 in API costs.** Here's what happened:

<table>
<tr>
<td align="center" width="33%">
<img src="docs/showcase/1-basic.png" width="250" /><br/>
<b>Gen 0 — Starting point</b><br/>
<sub>Basic 4-function calculator. Dark theme. No history, no memory, no extras.</sub>
</td>
<td align="center" width="33%">
<img src="docs/showcase/2-history.png" width="250" /><br/>
<b>Gen 2 — History + expressions</b><br/>
<sub>Agents added calculation history, expression display, backspace, and decimal support.</sub>
</td>
<td align="center" width="33%">
<img src="docs/showcase/3-memory.png" width="250" /><br/>
<b>Gen 4 — Memory + modes</b><br/>
<sub>Memory functions (MC/MR/M+/M-), undo/redo, number formatting, light theme, help.</sub>
</td>
</tr>
<tr>
<td align="center" width="33%">
<img src="docs/showcase/4-scientific.png" width="250" /><br/>
<b>Gen 5 — Scientific mode</b><br/>
<sub>sin/cos/tan, logarithms, factorials, powers, pi, e — full scientific calculator.</sub>
</td>
<td align="center" width="33%">
<img src="docs/showcase/5-currency.png" width="250" /><br/>
<b>Gen 7 — Currency + custom functions</b><br/>
<sub>Live currency conversion (USD/EUR), user-defined functions f(x), equation solver.</sub>
</td>
<td align="center" width="33%">
<img src="docs/showcase/6-themes.png" width="250" /><br/>
<b>Gen 8 — Color themes</b><br/>
<sub>The Lateral Thinker agent added a Halloween theme. Because why not.</sub>
</td>
</tr>
</table>

<details>
<summary><b>Stats from the evolution run</b></summary>

- **19 autonomous improvement cycles** over a single session
- **9 ideas merged** to main, **56% merge rate**
- **27 commits** total — ~1.4 commits per idea
- **Feature breakdown:** 41% features, 30% refactoring, 19% testing, 11% bug fixes
- **Total cost:** ~$7.70 in Anthropic API calls
- Bug fixes had a **100% merge success rate**
- The system fixed `0.1 + 0.2 = 0.3` (floating-point precision) on its own
- It added ARIA labels and screen reader support without being asked
- It refactored to a class-based architecture, then added Vitest unit tests for it

</details>

No human touched the code. The agents discovered what to improve, proposed how, implemented it in isolated worktrees, tested it, evaluated it, and merged it — generation after generation.

---

## Quick Start

```bash
# Build from source
git clone https://github.com/eranshir/evolver.git
cd evolver
cargo build --release

# Initialize evolver in any git project
cd /path/to/your/project
evolver init

# Let it run
ANTHROPIC_API_KEY=sk-... evolver run --generations 5
```

Three things happen simultaneously:
1. The **orchestrator** drives the generation loop
2. An **HTTP server** exposes a REST API + WebSocket event stream
3. An interactive **TUI** gives you real-time visibility and control

### Requirements

- Rust toolchain (edition 2021)
- An Anthropic API key (`ANTHROPIC_API_KEY` env var or `--api-key` flag)
- A git repository (evolver uses worktrees for isolated execution)
- Nothing else — SQLite is statically bundled

---

## The Agent Population

evolver ships with two kinds of agents:

### Pipeline Agents (structural, built-in)

These run the evolution infrastructure — they aren't evolved themselves:

| Agent | What It Does |
|-------|-------------|
| **Discovery** | Scans the project with file/grep/glob tools, identifies 3-7 improvement axes |
| **Research** | Gathers external knowledge, produces briefs with sources and relevance scores |
| **Failure Analyst** | Reads past failure records, extracts anti-patterns and dependency maps |
| **Allocator** | Pure logic (no LLM). Scores and classifies ideas into explore/exploit pools |
| **Integration Tester** | Runs the test suite, auto-detects test commands, compares against baseline |
| **Chaos Tester** | Adversarial testing: fuzz, boundary, null injection, concurrency, state corruption |
| **Simulated User** | 4-level evaluation pyramid: does it work? Is it good? Is it useful? Does it fit? |

### Ideation Agents (evolved, stored in global registry)

These are the ones that compete. 10 seed agents are created on `evolver init`:

| Agent | Focus |
|-------|-------|
| Performance Optimizer | Latency, throughput, allocations, N+1 queries, parallelism |
| Security Auditor | Injection flaws, auth gaps, crypto issues, OWASP Top 10 |
| Code Health Maintainer | Complexity, duplication, naming, coupling, SRP violations |
| UX Simplifier | CLI ergonomics, error messages, defaults, progress indicators |
| Test Coverage Improver | Edge cases, error paths, boundary conditions, race conditions |
| Documentation Enhancer | API docs, README sections, examples, ADRs |
| Error Handling Hardener | Swallowed errors, panics, timeouts, retry logic |
| API Ergonomics Reviewer | Naming consistency, type safety, builder patterns |
| Dependency Modernizer | Outdated deps, CVEs, deprecated APIs, bloat reduction |
| Lateral Thinker | Unconventional ideas, architectural shifts, cross-domain patterns |

**Each generation:** agents are scored on a composite metric (quality 40%, success rate 40%, cost efficiency 20%). The bottom 30% are retired. Top performers are selected for mutation — prompt tweaks, parameter adjustments, or tool configuration changes. Over time, the population converges on what works for your project.

The global registry persists across projects at `~/.evolver/registry.db` with full-text search and lineage tracking. You can trace any agent's ancestry chain back to its seed.

---

## Steering

evolver is autonomous but not uncontrollable. You can steer it at runtime:

**From the TUI:**
- Adjust priority weights per improvement axis (0-10 scale)
- Add your own ideas directly (`a` in Ideas view)
- Promote or demote ideas (`+`/`-`)
- Toggle between auto-merge and manual approval (`m` in Merge Queue)
- Approve or reject individual merges before they reach main (`y`/`n`)
- Pause, resume, or stop evolution at any time

**From the CLI:**
```bash
evolver status              # what's happening right now
evolver ideas               # list all ideas and their status
evolver history --format md # full evolution report
evolver registry search "performance"  # find agents by capability
evolver registry lineage <id>          # trace an agent's ancestry
```

**From the HTTP API** (default port 3742):
```bash
curl localhost:3742/status
curl -X POST localhost:3742/ideas -d '{"title":"Add rate limiting","description":"..."}'
curl -X PUT localhost:3742/steering -d '{"performance":8,"security":3}'
curl -X PUT localhost:3742/merge-mode -d '{"mode":"manual"}'
curl -X POST localhost:3742/merge-queue/<id>/approve
```

---

## The TUI

Built with [FrankenTUI](https://frankentui.com/) by [@doodlestein](https://x.com/doodlestein). Eight views, vim-style navigation (`j`/`k`/`g`/`G`), multi-project switching with `Tab`:

| Key | View | What You See |
|-----|------|-------------|
| `1` | **Dashboard** | Phase, active workers, cost tracking, color-coded activity log |
| `2` | **Workers** | Progress bars per worker, idea titles, explore/exploit pool, elapsed time |
| `3` | **Ideas** | Full idea list — add, prioritize, delete, retry failed ideas |
| `4` | **Registry** | Agent browser — role, generation, success rate, cost per agent |
| `5` | **History** | Markdown evolution report generated from the database |
| `6` | **Failures** | Past failures with error details — the system's memory |
| `7` | **Research** | Knowledge briefs from external research phases |
| `8` | **Merge Queue** | Manual merge approval — the human checkpoint |

The TUI auto-discovers all running evolver daemons via `~/.evolver/daemons.json` and lets you switch between projects.

---

## Architecture

```
evolver-rs/
├── crates/
│   ├── evolver-core       # Types, database (SQLite/WAL), config, state, daemon discovery
│   ├── evolver-agents     # Claude API client, agent loop engine, tools, all agent impls
│   ├── evolver-registry   # Global agent registry, FTS5 search, evolution algorithm
│   ├── evolver-daemon     # CLI binary, HTTP/WS server (axum), orchestrator, git worktrees
│   ├── evolver-tui        # Terminal UI (ratatui), 8 views, real-time WebSocket events
│   └── evolver-web        # WASM browser component (thin fetch-based API client)
```

**Key design decisions:**
- **Isolated execution**: Every idea is implemented in its own git worktree. Workers never touch the main branch. Failed ideas are discarded with zero risk.
- **Budget-aware**: Configurable per-generation cost caps ($5 default). The system tracks token usage and cost per agent, per idea, per generation.
- **Adaptive explore/exploit**: The ratio (default 70/30) self-adjusts based on prior generation performance. If exploration is yielding results, it gets more budget. If not, exploitation takes over.
- **No runtime dependencies**: Single binary. SQLite bundled statically. Just Rust, an API key, and a git repo.

---

## Configuration

After `evolver init`, tune `.evolver/config.toml`:

```toml
[general]
concurrency = 4                    # parallel workers
max_generations = 1                # 0 = unlimited
model = "claude-sonnet-4-5-20250929"
worker_timeout_minutes = 30

[budget]
max_cost_per_generation = 5.0      # USD cap per generation
explore_exploit_ratio = [70, 30]   # % explore vs exploit
adaptive_ratio = true              # auto-adjust ratio based on results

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

---

## HTTP API Reference

Full REST API on port 3742 (auto-fallback if in use):

| Method | Path | Description |
|--------|------|-------------|
| `POST` | `/run` `/stop` `/pause` `/resume` | Control signals |
| `GET` | `/status` `/info` | Daemon status, project info |
| `GET/POST` | `/ideas` | List or submit ideas |
| `POST` | `/ideas/{id}/priority` | Adjust idea priority |
| `POST` | `/ideas/{id}/retry` | Retry a failed idea |
| `GET/PUT` | `/steering` | Read/write axis priority weights |
| `GET/PUT` | `/merge-mode` | Toggle auto/manual merge mode |
| `POST` | `/merge-queue/{id}/approve` | Approve a pending merge |
| `POST` | `/merge-queue/{id}/reject` | Reject a pending merge |
| `GET` | `/registry/agents` | List all agents |
| `GET` | `/registry/search?q=...` | Full-text search agents |
| `GET` | `/registry/lineage/{id}` | Agent ancestry chain |
| `GET` | `/history?format=md\|html` | Evolution history report |
| `GET` | `/failures` | Failure records |
| `GET` | `/ws` | WebSocket real-time event stream |

---

## Background

evolver was built as a concrete exploration of what happens when you give software agents the machinery of evolution: variation, selection, inheritance, and — crucially — the ability to modify their own selection landscape.

The ideas behind it are described in depth in [Custody: When Evolution Learned to Pay Its Own Bills](https://eranshir.substack.com/).

## License

MIT
