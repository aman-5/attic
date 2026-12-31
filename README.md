# 🗄️ Attic

**A local MCP server that gives AI coding agents fast, evidence-backed
understanding of any codebase — Python, Java/Spring, Kotlin,
JavaScript/TypeScript, Go, AEM and more — across one repository or many.**

[![CI](https://github.com/aman-5/attic/actions/workflows/ci.yml/badge.svg)](https://github.com/aman-5/attic/actions/workflows/ci.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-MIT)
[![Rust 2024 edition](https://img.shields.io/badge/rust-2024%20edition-orange.svg)](rust-toolchain.toml)

Your repositories on disk are always the source of truth. Every index and
graph Attic builds is derived, local and disposable — and Attic never writes
into your projects.

## What you get

| | |
|---|---|
| 🔎 **Hybrid search** | Local lexical search combined with explicit code relationships; no model inference or vector index |
| 🧬 **Code structure** | Symbols, definitions, imports and call/inheritance relationships for Java, Python, Go, JS/TS and 11 more languages |
| ⚡ **Always current** | A debounced file watcher re-indexes verified changes; periodic reconciliation is the fallback |
| ✅ **Evidence, not guesses** | `context` answers cite verified source spans — or say `INSUFFICIENT_EVIDENCE` |
| 🕸️ **Many repositories** | One workspace spanning unrelated folders, with cross-repo dependency edges from Maven, Gradle, npm, Go, Python, OSGi, AEM and git submodules |
| 🧠 **Project knowledge** | Drop Markdown notes in `~/.attic/knowledge/` (on by default); answer-mode `context` can include them unless you set an explicit path scope |
| 🔒 **Local-first** | Indexing and retrieval require no cloud service, model download or external database |

## Contents

- [Quick start](#quick-start) — install, connect, index
- [Pick your stack](#pick-your-stack) — Python · Java/Spring/Kotlin · JS/TS · Go · AEM · everything else
- [Ask questions](#ask-questions) · [Storage and startup](#storage-and-startup) · [MCP tools](#mcp-tools)
- [How it works](#how-it-works) · [Workspaces](#workspaces)
- [Configuration](#configuration) — files, `attic.toml`, environment variables
- [Languages & analyzer plugins](#languages--analyzer-plugins)
- [Troubleshooting](#troubleshooting) · [Build from source](#build-from-source) · [Documentation](#documentation)

## Quick start

### 1 · Install

<details open>
<summary><b>macOS / Linux</b></summary>

```sh
git clone https://github.com/aman-5/attic
cd attic
./setup.sh
```

</details>

<details>
<summary><b>Windows (PowerShell)</b></summary>

```powershell
git clone https://github.com/aman-5/attic
cd attic
./setup.ps1
```

</details>

The script downloads the prebuilt binary for your platform, refuses to install
it unless its published SHA-256 checksum matches, installs it as
`~/.attic/attic-server` (`attic-server.exe` on Windows) without admin rights,
and prints MCP configuration with the real path filled in. No Rust toolchain,
GPU runtime or embedding model is needed. Alternatively,
[build it yourself](#build-from-source).

### 2 · Connect your AI client

Attic speaks MCP over **stdio**: your client launches it — there is no port or
URL to manage. Pick your client:

<details>
<summary><b>Claude Desktop</b></summary>

Add to `claude_desktop_config.json`:

```json
{
  "mcpServers": {
    "attic": { "command": "/Users/you/.attic/attic-server" }
  }
}
```

</details>

<details>
<summary><b>Claude Code</b></summary>

```sh
claude mcp add attic -- ~/.attic/attic-server
```

Or commit a project-level `.mcp.json` with the same `mcpServers` block as
Claude Desktop.

</details>

<details>
<summary><b>VS Code (GitHub Copilot agent mode)</b></summary>

Add to `.vscode/mcp.json` (or your user MCP configuration):

```json
{
  "servers": {
    "attic": {
      "type": "stdio",
      "command": "C:\\Users\\you\\.attic\\attic-server.exe"
    }
  }
}
```

</details>

<details>
<summary><b>Cursor</b></summary>

Add to `~/.cursor/mcp.json` (all projects) or `.cursor/mcp.json` (one
project) — the same `mcpServers` block as Claude Desktop.

</details>

<details>
<summary><b>Any other MCP client</b></summary>

- **command**: absolute path to `attic-server` (`attic-server.exe` on Windows)
- **args**: none
- **transport**: stdio
- **env** *(optional)*: any variable from the
  [environment reference](#environment-variables), e.g.
  `"ATTIC_WORKSPACE_ROOT": "/path/to/repo"`

</details>

### 3 · Tell your AI what to index

> Configure Attic with these repositories: `~/code/orders-service`,
> `~/code/web-app`, `D:\work\shared-libs`

The client calls Attic's `workspace` tool. Attic validates each root, indexes
it, starts watching it and remembers the workspace (in `~/.attic/config/config.toml`)
across restarts. Roots can live anywhere; they do not need a common parent or
to be Git submodules.
Ask *"What's Attic's status?"* at any time to see progress.

Prefer configuration to conversation? Set `ATTIC_WORKSPACE_ROOT` (one
repository) or `ATTIC_CONFIG` (a list) in the client's `env` block — see
[Workspaces](#workspaces).

## Pick your stack

Every text file is searchable from the first index. Languages with an analyzer
plugin also get symbols and relationships. Dependency and build-output folders
(`node_modules/`, `target/`, `build/`, `dist/`, `out/`, `.venv/`, `venv/`,
`__pycache__/`, `.gradle/`, `.next/`, `coverage/`, …) and everything in
`.gitignore` are skipped automatically.

<details>
<summary><b>🐍 Python</b> — Django, FastAPI, Flask, data/ML</summary>

- **Understands:** modules, classes, functions and methods, imports, calls.
- **Cross-repo edges:** `pyproject.toml` and `requirements*.txt` dependencies
  between your own packages.
- **Also skipped by default:** `.pytest_cache/`, `.tox/`, `env/`.
- **Try:** *"Where is the Celery retry policy configured?"* ·
  *"What calls `charge_card`?"*

```toml
# ~/.attic/config/attic.toml (optional)
[indexing]
exclude = ["**/migrations/versions/**", "notebooks/**"]
```

</details>

<details>
<summary><b>☕ Java / Spring / Kotlin</b> — Spring Boot, Maven, Gradle</summary>

- **Understands:** Java classes, interfaces, methods, fields, imports,
  inheritance and calls; Kotlin classes, objects, companions, functions and
  type aliases.
- **Cross-repo edges:** `pom.xml`, `build.gradle(.kts)` and
  `settings.gradle(.kts)` — *"which services depend on `common-auth`?"*
- **Try:** *"Show every implementation of `PaymentGateway`"* ·
  *"Which controller handles `/orders/{id}`?"* ·
  *"If I change `OrderService.create`, what may break?"*

```toml
# ~/.attic/config/attic.toml (optional)
[indexing]
exclude = ["**/generated-sources/**"]
```

</details>

<details>
<summary><b>🟨 JavaScript / TypeScript</b> — Node, React, Next.js, Angular</summary>

- **Understands:** functions, classes, exports, ESM imports and `require`,
  calls — including JSX/TSX.
- **Cross-repo edges:** `package.json` dependencies, including workspaces.
- **Try:** *"Where is the auth token refreshed?"* ·
  *"Which components use `useCart`?"*

```toml
# ~/.attic/config/attic.toml (optional)
[indexing]
exclude = ["**/*.min.js", "public/vendor/**"]
```

</details>

<details>
<summary><b>🐹 Go</b></summary>

- **Understands:** packages, functions, methods, types, module imports, calls.
- **Cross-repo edges:** `go.mod` `require`/`replace` between your modules.
- **Try:** *"Where is the gRPC server started?"* ·
  *"Which modules import `internal/billing`?"*

</details>

<details>
<summary><b>🧱 Adobe Experience Manager (AEM)</b></summary>

- **Understands:** JCR content (`.content.xml`, `*.xml` under `jcr_root/`)
  with resource types, super types and templates; HTL templates and
  `data-sly-use`/`include`/`resource` targets; OSGi configurations (PIDs, run
  modes, properties); clientlib manifests. Plain HTML/XML/JSON outside AEM
  layouts is left to the regular analyzers.
- **Cross-repo edges:** OSGi `MANIFEST.MF` bundles and exported/imported
  packages; component `sling:resourceSuperType` inheritance.
- **Try:** *"Which components extend `core/wcm/components/text`?"* ·
  *"What OSGi config sets the payment endpoint on publish?"*

</details>

<details>
<summary><b>🧩 Everything else</b></summary>

- **Symbols, imports, inheritance and calls:** C, C++, C#, Ruby, PHP, Scala,
  Swift, Lua, Rust, Kotlin and Dockerfile get the same full analysis as Java.
  Where a language cannot be resolved exactly (Rust macros, C++ templates,
  Ruby/PHP dynamic calls) results are marked partial, never guessed.
- **JSON:** canonical subtree chunks with JSON-pointer addresses, so
  near-identical environment exports are stored and searched once.
- **Any other text** (YAML, SQL, Markdown, shell, …): full-text
  search.
- Missing a language? See
  [Languages & analyzer plugins](#languages--analyzer-plugins).

</details>

## Ask questions

Just talk to your AI client — it calls Attic's tools for you:

```text
"Find where authentication tokens are validated."
"Show me every implementation of PaymentProvider."
"Which repositories depend on the shared auth package?"
"If I change UserService.create(), what may be affected?"
"Explain how checkout flows from the API to persistence."
"Find the configuration controlling retry behaviour."
```

Content tools become available only after required index verification.
MCP initialization, tool discovery and process status do not wait for database
verification. An initializing request returns an explicit retryable response;
a verification failure returns an error, never unchecked content.

## Freshness: every answer is checked against your files

Before `context`, `file` or `repo_map` read any index data, Attic checks the
saved files of every repository the answer uses — Git repositories and plain
folders alike — and re-indexes whatever changed (branch switch, pull, edits,
deletes, renames). File watchers only make this check faster; they never decide
whether an answer is current.

- Unchanged files are recognized by size, timestamps and file id without being
  read (Git's racy-file rule protects edits made right after a check).
- Every response carries a `freshness` block: a `version_token`, how many
  repositories were verified, and the `branch` + `commit` of those that were
  re-indexed or have unreadable files.
  Pass the token to later calls of the same answer; if the code changed in
  between, the call fails with `VERSION_EXPIRED` instead of mixing versions.
  When the full block does not fit `max_bytes`, `context` keeps the answer and
  shortens the block to the token, a repository count and unavailable
  repositories, marked `detail_omitted: "response_limit"`.
- When one repository is named, only that one is checked. Its answer can still
  show relationships to others, marked `relationships_freshness`.
- `expected_branch` / `expected_commit` refuse with `BRANCH_MISMATCH` when a
  different branch is checked out.
- `at_commit` answers from a named commit (e.g. the deployed production SHA)
  without touching your checkout; with `{repository_id: commit}` cross-repository
  links are resolved for exactly those commits.
- Cross-repository links are rebuilt from the indexed dependency files
  (`package.json`, `pom.xml`, `go.mod`, OSGi manifests, `.proto`, …) before an
  answer uses them, with `UNRESOLVED` / `AMBIGUOUS` outcomes and a
  `version_compat` verdict (`COMPATIBLE` / `INCOMPATIBLE` / `UNCHECKED`).
- A missing, unmounted or unreadable folder is reported
  (`SOURCE_UNAVAILABLE`), never treated as "everything was deleted".
- `deep_verify: true`, or `[freshness] always_hash_paths` in `attic.toml`,
  hashes every file (network drives, cloud-sync folders).

Errors are JSON `{code, retryable, message}`. Measured cost and the full design:
[docs/freshness.md](docs/freshness.md).

## Storage and startup

SQLite stores graph relationships as nodes and edges alongside lexical indexes
and evidence. A graph is a data model, not a separate database product. No
MySQL service, Python sidecar, cloud Graphify instance or custom storage engine
is required.

The daemon owns initialization, so reconnecting clients share its progress
and do not restart verification. The first launch becomes the **daemon**:
it owns one catalog writer and one writer per open repository store, watchers
and recovery. Each later launch becomes a thin **relay** to that daemon.
Large integrity checks may still take
longer than 30 seconds; keeping MCP responsive does not make unchecked content
safe to serve.

Embedding generation, models, model downloads, GPU inference and vector search
have been removed. Graph and lexical retrieval do not guarantee equivalent
recall for vague conceptual queries; identifiers, framework relationships and
explicit dependency contracts remain grounded in source evidence.

## MCP tools

| Tool | What it does |
|---|---|
| `egm` | EGM activation status (listed, like `answer_review`, only while EGM is enabled), user enable/disable commands, and mode-aware host reviewer guidance |
| `answer_review` | Deliver bounded sanitized source evidence and finalize clean or explicitly limited host-attested codebase-answer reviews |
| `context` | Evidence-backed answers (`FAST` / `NORMAL` / `DEEP`), lexical `SEARCH`, or bounded syntactic `REFERENCES` |
| `file` | Bounded, secret-scanned live-file ranges (or up to 16 `ranges` in one call), JSON pointers and indexed units; JSON outlines and in-file literal/regex search |
| `repo_map` | Bounded structure/statistics; `path_prefix`, `max_depth`, file pagination and explicit byte budget |
| `status` | Readiness, indexing/watcher state, resource pressure, retrieval telemetry (`retrieval_telemetry`: recent plan outcomes by mode/result) |
| `workspace` | `inspect` / `add` / `remove` / `set` repository roots at runtime (persisted) |
| `logging` | Turn the file log on/off or change its level (`error`…`trace`) instantly, no restart. To keep a level across restarts set `[logging] file_level` in `attic.toml` |
| `debug_drain_task` | Admin: run one pending incremental task synchronously |
| `spec` | EGM citation verification, review packs, human-approved fenced waves and drift checks; advertised only when enabled |

The exact schemas come from `make_tools()` in `crates/attic-server/src/tools.rs`
and the `spec_tool::tool()` adapter, and are returned by `tools/list`.

### EGM mode: enable, disable, inspect

EGM workflow support is enabled by default for all active roots, in autopilot,
report-only mode. An existing `planning.enabled = false` remains disabled;
explicitly enable it to change that setting. No handwritten configuration is required:

```text
attic egm enable --root PATH --mode manual
attic egm enable --root PATH --mode autopilot
attic egm status
attic egm guidance
attic egm disable
```

For the default Windows installation (if `attic` is not on `PATH`):

```powershell
& "$env:USERPROFILE\.attic\attic-server.exe" egm enable --root "C:\path\to\repo" --mode manual
& "$env:USERPROFILE\.attic\attic-server.exe" egm status
& "$env:USERPROFILE\.attic\attic-server.exe" egm disable
```

Restart the Attic MCP server after a configuration change; reconnecting to an
already-running daemon does not reload its settings. The `egm` tool reports the
running server's mode even while the `spec` tool is disabled.
The built-in default selects all active roots. With no existing root selection,
`enable` selects the current directory; otherwise it preserves the configured
roots, mode and enforcement. An unspecified mode defaults to autopilot.
`--all-roots` selects all active workspace roots; `--enforce` explicitly
enables budget enforcement. Neither command adds workspace membership, installs
hooks/reviewers, starts a daemon, reindexes, nor approves a spec.
With EGM enabled, server startup opens the EGM state database, and subsequent
normal indexing records analysis receipts. It does not initiate reindexing.

Manual mode asks before each workflow step. Autopilot guidance advances
agent-owned steps but **always stops for human approval**. Your host supplies
separate reviewer contexts; Attic supplies verified file-delivered packs and
governance, not an agent runner or a security sandbox. Use `egm action=guidance`
for the three reviewer missions without requiring an upstream plugin.
MCP initialization asks cooperating hosts to review codebase answers via
`answer_review` and label unavailable or incomplete reviews **unreviewed**.
Preparation delivers the exact versioned sanitized evidence to be reviewed.
Review-result JSON is capped at 512 KiB and encoded MCP results at the server's
1 MiB output limit; oversized evidence is rejected, never truncated. Drafts
containing detected secret-like text are refused and safely redacted in the
unreviewed response; reviewer findings are redacted before return. Redacted evidence
requires explicit reviewer acknowledgment and a claim-assessability attestation,
and successful results are labeled `reviewed_host_attested_limited`. Attic
cannot force clients to follow these instructions or launch independent
reviewers. Neither host-attested status proves reviewer isolation, complete
reviewer access, or correctness. Plan approval requires two clean host-attested
rounds. Enabling EGM alone does not review an answer or plan.
See [the complete EGM workflow](crates/attic-spec/README.md) for citations,
approval, hooks, leases and recovery.

`repo_map` defaults to 200 matching files, depth 4 and a 32 KiB JSON-text cap.
Use `coverage.next_offset` with unchanged filters to continue. `max_bytes` is
4096-131072, `limit` is 1-1000, and `max_depth` is 1-32. Omitted children,
diagnostics, incomplete coverage and required narrowing are explicit.
Pagination does not pin an index snapshot across calls; restart after reindexing.

Answer responses keep context, claims and evidence at the top level;
`repository_answers` contains compact per-repository summaries, not duplicate
answers. Identical excerpts share a body while preserving all source citations.
Rejected-evidence counts/reasons are always present; pass
`include_diagnostics: true` for individual rejected items. Response `telemetry`
reports server timings, exact JSON-text bytes and `approx_tokens` (bytes/4, an
estimate of model cost), not client/model latency.
`context` responses are capped at 64 KiB for FAST, 128 KiB for NORMAL,
SEARCH and REFERENCES, and 256 KiB for DEEP. Pass `max_bytes` (8192-262144)
to lower the cap for one call; it never raises the mode cap. Omitted material
and narrowing or continuation guidance appear in `response_budget`.
See [response quality and latency diagnosis](docs/PERFORMANCE.md).

Across several repositories, `SEARCH` hits and answer excerpts are ordered by
how many of the query's words they contain, then by score. A repository whose
best match contains fewer words than the overall best contributes one hit or
excerpt; pass `repository` to see the rest of it.

`SEARCH` combines adjacent terms with ranked OR; `match_mode: "all"` restores
strict adjacent-term matching. Quoted phrases, uppercase `AND`/`OR`/binary
`NOT` and parentheses are supported. Use `repository` (unambiguous active
name, UUID or absolute root), `repository_id`, and one of `path`,
`path_prefix`, or `path_glob` to limit retrieval. Inferred filename ambiguity
or missing paths are reported rather than silently treated as an explicit
scope. Without an explicit path scope, answer modes may supplement a selected
repository with central knowledge and workspace dependency relationships;
SEARCH and REFERENCES remain scoped to the selected repository.

`file` accepts `ranges: [{path, start_line?, end_line?}, ...]` (1-16 entries,
one repository) to read several SEARCH hits in one round trip instead of one
call per hit. `ranges` cannot be combined with other selectors. Each range
uses the normal secret-scanned read; a failing range reports an inline error
without hiding the others. Total output is capped at 128 KiB: ranges that do
not fit are listed as omitted and never cut mid-range.

JSON search results may include a `json_pointer`, `retrieval_unit_id` and
indexed source locations. Pass that ID to `file` as `unit_id`
(`retrieval_unit_id` is still accepted as an alias). Locations are
`indexed_unverified`: expand with
`file` against current sanitized content, and treat `position_basis` as
authoritative for byte offsets. Legacy JSON units without source positions
require reanalysis. Unit expansion can select an indexed array group; indices
may have changed since indexing.

`REFERENCES` finds literal JSON keys/string values and text matches in bounded
sanitized indexed files. Its definition/reference labels are syntactic, not
semantic resolution. An empty result proves absence only when
`coverage.absence_proven` is true for a fully scanned, current, safe exact
file. Other coverage can be incomplete; use returned continuation fields or
narrow the scope. Defaults are 32 files and 100 matches, with maxima of 64
files and 200 matches.

To use these changes in an existing installation, rebuild/install the server,
restart the MCP server/daemon, and reindex affected repositories so JSON
locations use the updated analyzer. Existing legacy locations are not
presented as verified source positions.

## How it works

```mermaid
flowchart LR
    MCP[MCP handshake and status] --> R[Readiness gate]
    Files[Local source files] --> Parse[Bounded discovery and analyzers]
    Parse --> Index[(Lexical index, graph and evidence)]
    Index --> Verify[Verification and freshness checks]
    Verify --> R
    R --> Answer[Evidence-backed context]
```

Parsing produces symbols and explicit relationships; lexical retrieval finds
source candidates, graph traversal expands connected evidence, and evidence
gates reject unsupported or stale claims. AEM XML/HTL/clientlibs and package
manifests remain local. Ambiguous names are not invented dependency edges.

## Workspaces

A workspace is a set of repository roots anywhere on disk. It is resolved in
this order (sources are never mixed):

| # | Source | Use it for |
|---|---|---|
| 1 | `ATTIC_CONFIG=<file>` | A checked-in or shared list of repositories |
| 2 | `<ATTIC_HOME>/config/config.toml` | The default — written by the `workspace` tool, survives restarts |
| 3 | `ATTIC_WORKSPACE_ROOT=<dir>` | One repository, configured from the MCP client's `env` |
| 4 | *(none)* | First run: Attic starts unconfigured and waits for the `workspace` tool |

`ATTIC_CONFIG` and `ATTIC_WORKSPACE_ROOT` are mutually exclusive. Both config
files use the same small format:

```toml
[[repositories]]
path = "/home/you/code/orders-service"

[[repositories]]
path = 'D:\work\shared-libs'
```

Each root is validated and indexed independently: a missing or unreadable root
is reported by `status` and skipped, never blocking the others. A directory
containing several git repositories is split into one repository per nested
`.git`. Cross-repository edges are resolved across the configured members only.

## Configuration

Attic works with zero configuration. Everything below is optional.

### Where things live

Everything is under `ATTIC_HOME` (default `~/.attic`) — never inside your
repositories and never in Hugging Face's global `~/.cache/huggingface` cache:

| Path | Contents |
|---|---|
| `attic-server(.exe)` | Installed binary (MCP configs point here) |
| `data/catalog.db` (+ `-wal`, `-shm`) | Workspace membership and bounded cross-repository metadata |
| `data/repositories/<stable-id>/index.db` (+ `-wal`, `-shm`) | Repository-local graph, lexical index and source evidence |
| `config/config.toml` | Workspace membership (`[[repositories]]`) |
| `config/attic.toml` | Tunables (below); a commented template is written on first run |
| `knowledge/` | Your central project-knowledge notes; answer-mode `context` can include them unless an explicit path scope is set. Created on first start; move or disable with `[knowledge]` in `attic.toml`. See [`knowledge/README.md`](knowledge/README.md) |
| `logs/` | Daily file log — off by default, created only after `logging {"action":"on"}` |
| `backups/` | Historical backups, preserved; not automatically purged |
| `run/attic.lock`, `run/attic.ipc` | Daemon election and relay address |

Removing a repository immediately excludes its index and touching relationships
from new requests. Owned index files are reclaimed after outstanding leases drain;
other repositories are not reindexed. Re-adding before reclamation cancels future
cleanup, but cannot restore already deleted records. Missing source folders alone
never authorize deletion. Legacy `attic.db`, `semantic.db` and model caches remain
untouched until explicitly cleaned up; this version does not use or download models.

### `attic.toml`

Precedence is **environment variable › `attic.toml` › automatic default**.
Every resource value is validated and then clamped to what the machine can
support; unknown keys, zero sizes and unknown analyzer ids stop startup with a
clear error. Restart Attic after editing.

<details>
<summary><b>Full <code>attic.toml</code> reference</b></summary>

**`[resources]`** — defaults depend on the automatically selected mode
(low / balanced / performance):

| Key | Default | Effect |
|---|---|---|
| `mode` | `"auto"` | `auto` picks a tier from RAM/CPU; or force `"low"`, `"balanced"`, `"performance"` |
| `total_memory_budget_mib` | 2048 / 4096 / 8192 | Memory budget enforced by the resource monitor |
| `min_free_memory_mib` | 256 / 400 / 400 | Background work pauses below this much free memory |
| `max_foreground_queries` | 32 / 64 / 128 | Concurrent MCP requests |
| `scheduler_workers` | 2 / 2 / 8 | Concurrent incremental re-index tasks and repository bootstraps |
| `writer_batch_size` | 128 / 256 / 512 | Mutations per database transaction |
| `writer_flush_interval_ms` | 100 / 50 / 25 | Maximum delay before a partial batch commits |
| `writer_queue_capacity` | 256 / 512 / 1024 | Pending mutations before back-pressure |
| `max_io_ops_per_sec` | 100 / 200 / 400 | Commit rate limit |

Old `[semantic]`/`[embedding]` tables and embedding resource overrides are
recognized only for upgrade compatibility. They cannot enable a model; startup
warns that these settings should be removed. Other unknown configuration keys
still fail closed.

**`[indexing]`**

| Key | Default | Effect |
|---|---|---|
| `exclude` | `[]` | Extra glob patterns to skip, on top of `.gitignore` and built-in defaults |
| `structural` | `true` | `false` = lexical-only indexing (kill-switch) |
| `max_units_per_file` | `100000` | Fail-closed per-file ceiling: exceeding it aborts the run instead of truncating |
| `analysis_threads` | `0` | Per-file analysis threads; `0` = logical CPUs minus two |
| `analyzers` | `[]` | Enable only these plugins (empty = all) |
| `disabled_analyzers` | `[]` | Disable plugins; their files stay searchable |

**`[knowledge]`**

| Key | Default | Effect |
|---|---|---|
| `enabled` | `true` | `false` turns project knowledge off; no folder is created |
| `dir` | `<ATTIC_HOME>/knowledge` | Use another folder instead (must already exist; only the default is created for you). Answer-mode `context` can include central notes unless an explicit path scope is set; the folder's own `README.md` is skipped. A bad path is reported in `status` → `knowledge` and never stops startup. See [`knowledge/README.md`](knowledge/README.md) |

**`[logging]`**

| Key | Default | Effect |
|---|---|---|
| `file_level` | off | Persist file logging at `off`, `error`, `warn`, `info`, `debug`, or `trace`; the `logging` tool can override it until the next restart |

</details>

### Environment variables

<details>
<summary><b>Full environment variable reference</b></summary>

**Workspace and paths**

| Variable | Effect |
|---|---|
| `ATTIC_HOME` | Attic's home directory (default `~/.attic`); empty is an error |
| `ATTIC_DB_PATH` | Explicit database file; its folder becomes the home when `ATTIC_HOME` is unset |
| `ATTIC_CONFIG` | Workspace config file listing `[[repositories]]` |
| `ATTIC_WORKSPACE_ROOT` | Single repository root (not persisted) |

**Resources** — same meaning as the `attic.toml` keys:

| Variable | `attic.toml` key |
|---|---|
| `ATTIC_RESOURCE_MODE` | `mode` |
| `ATTIC_TOTAL_MEMORY_BUDGET_MIB` | `total_memory_budget_mib` |
| `ATTIC_MIN_FREE_MEMORY_MIB` | `min_free_memory_mib` |
| `ATTIC_MAX_FOREGROUND_QUERIES` | `max_foreground_queries` |
| `ATTIC_SCHEDULER_WORKERS` | `scheduler_workers` |
| `ATTIC_WRITER_BATCH_SIZE` | `writer_batch_size` |
| `ATTIC_WRITER_FLUSH_INTERVAL_MS` | `writer_flush_interval_ms` |
| `ATTIC_WRITER_QUEUE_CAPACITY` | `writer_queue_capacity` |
| `ATTIC_MAX_IO_OPS_PER_SEC` | `max_io_ops_per_sec` |
| `ATTIC_MAX_BACKGROUND_WORKERS` | *(env only)* background admission slots |
| `ATTIC_PER_REPO_MEMORY_BUDGET_MIB` | *(env only)* per-repository memory budget (default 512) |

Resource variables **fail closed**: a set but unparsable value (for example
`ATTIC_WRITER_BATCH_SIZE=abc`) stops startup with an error naming the
variable. Empty values count as unset.

**Process and logging**

| Variable | Effect |
|---|---|
| `ATTIC_DAEMON_IDLE_TIMEOUT_MS` | How long the daemon waits with no clients before exiting (default `90000`; `0` = exit when the last client disconnects) |
| `ATTIC_LOG` / `RUST_LOG` | Log filter (`tracing` syntax, default `info`); `ATTIC_LOG` wins. Logs go to stderr — stdout carries only MCP |

Test-only fault-injection and benchmark variables are listed in
[`docs/PLAYBOOK.md`](docs/PLAYBOOK.md#development).

</details>

## Languages & analyzer plugins

| Tier | Languages | You get |
|---|---|---|
| **Full** (hand-written tree-sitter) | Java · Python · Go · JavaScript · TypeScript (incl. TSX) · Kotlin · Scala · Lua · Ruby · PHP · Swift · C · C++ · C# · Rust · Dockerfile | Symbols, definitions, imports, inheritance, calls. Partial (and marked so) where exact resolution is impossible: Rust macros, C++ templates, Ruby/PHP dynamic calls; Lua has no inheritance; Dockerfile has build stages instead of calls |
| **Platform** | AEM · JSON | JCR/HTL/OSGi structure and imports · canonical JSON subtrees |
| **Search** | Everything else | Full-text search |

Each language or platform is an **analyzer plugin** with a config-facing id:
`aem`, `java`, `python`, `go`, `javascript`, `typescript`, `json`, `c`, `cpp`,
`ruby`, `csharp`, `scala`, `php`, `swift`, `lua`, `rust`, `kotlin`,
`dockerfile`. Turn plugins on or off in `attic.toml`:

```toml
[indexing]
analyzers = ["java", "kotlin", "typescript"]   # only these (empty = all)
disabled_analyzers = ["php"]                   # files stay searchable
```

Adding a language is a self-contained change — the pipeline, storage and
server never change. A language whose tree-sitter grammar exists needs one
tags query plus one catalog line; a new platform implements the four-method
`AnalyzerPlugin` trait. Step-by-step guide:
[`docs/PLAYBOOK.md` → Adding a language](docs/PLAYBOOK.md#adding-a-language-or-platform).

## Troubleshooting

<details>
<summary><b>Common issues</b></summary>

| Symptom | What to check |
|---|---|
| Client can't connect | The `command` path is absolute and correct; startup errors are on **stderr** (stdout carries only MCP) |
| Initialization fails | `status` and stderr report the cause; content remains unavailable after invalid configuration or failed integrity checks |
| "workspace not configured" | Expected on first run — ask your AI to configure Attic, or set `ATTIC_WORKSPACE_ROOT` |
| A file is missing | It is in `.gitignore`, a built-in skipped folder, or an `[indexing] exclude` pattern |
| Results look stale | `status` → `incremental.state`; the `file` tool always reads live from disk and flags drift |
| "server busy" / high memory | `status` → `resource_pressure`; raise `total_memory_budget_mib` or `max_foreground_queries` |
| Two windows, one database | Supported — the second launch relays to the daemon automatically |

Do not delete `.attic` or its WAL files while Attic runs. Existing legacy
`attic.db`, `semantic.db` and model caches are preserved during upgrade; they
are not used to justify serving unchecked data. Keep configuration and
`knowledge/` when performing an explicitly scoped reindex or cleanup.

</details>

## Build from source

Use the Rust toolchain declared in `rust-toolchain.toml` plus a C compiler for
tree-sitter grammars. Windows requires MSVC Build Tools and its SDK.

```powershell
$env:CARGO_BUILD_TARGET = 'x86_64-pc-windows-msvc'
cargo xtask all
```

```sh
cargo xtask all
```

`all` formats, checks, runs tests, builds release and installs the binary.
Installation replaces only the selected installation's executable; model setup
and model downloads no longer run. No GPU feature flags are required.

## Documentation

| Doc | Covers |
|---|---|
| [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) | System design: pipeline, process model, storage, evidence, security, recovery |
| [`docs/PLAYBOOK.md`](docs/PLAYBOOK.md) | Operations and development: status, recovery, adding languages, testing, releasing |
| [`docs/PERFORMANCE.md`](docs/PERFORMANCE.md) | Local lexical/structural indexing performance and benchmarking |
| [`knowledge/README.md`](knowledge/README.md) | 🧠 Teach Attic the "why": project-knowledge notes in under a minute |
