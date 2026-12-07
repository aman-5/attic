# Agent-Ready Installation & Verification Runbook: Attic + ECC + Caveman

> **Agent Execution Directive:** You are executing an automated, environment-agnostic installation and verification runbook. Do not assume a specific IDE, CLI, or desktop client unless detected during Phase 1. Always inspect before modifying, verify every installation step with shell commands, and preserve existing user configurations.

---

## Phase 0: Mandatory Pre-Flight User Prompts

Before cloning repositories or modifying global directories, **stop and ask the user** the following questions if the answers are not already provided in your context:

1. **Repository Clone Directory:** *"Where on your machine would you like me to clone the source repositories (e.g., ECC, Attic)? Please provide a base folder path (for example, `C:\Projects\AI-Tools` or `~/ai-tools`)."*
2. **Target AI Environment(s):** *"Which AI coding clients or custom agent runtimes should I configure globally (e.g., GitHub Copilot Desktop, Claude Code, Cursor, Windsurf, Cline, or a custom agent directory)? If you aren't sure, I can auto-detect what is installed on your machine."*
3. **Scope Preference:** *"Should these tools be installed globally for all projects (recommended), or scoped to a single workspace?"*

---

## Phase 1: Automated Environment & Prerequisite Discovery

Execute a single read-only discovery check to identify the operating system, shell, runtime tools, and existing AI configurations.

### 1.1 Check Core Prerequisites
Run the following checks (adapt syntax for PowerShell on Windows or Bash/Zsh on macOS/Linux):

- **OS & Architecture:** Identify Windows vs. macOS vs. Linux.
- **Required Runtimes:** Verify `git`, `node`, and `npm` (or `npx`) are available in `PATH` and record their versions.
- **Existing AI Client Directories:** Check for the presence of global configuration folders:
  - `~/.copilot/` (`skills/`, `agents/`, `instructions/`, `hooks/`, `servers/`)
  - `~/.claude/` (`skills/`, `agents/`, `CLAUDE.md`, MCP settings)
  - `~/.cursor/`, `~/.windsurf/`, `~/.cline/`, or user-specified custom agent directories.

### 1.2 Check Existing Installations (Do Not Duplicate)
Before installing anything, scan the user's system and global configuration folders for existing installations:
- **Attic:** Check if Attic is already cloned, built, or registered in any MCP server configuration.
- **ECC (Everything Claude Code):** Check if the `ECC` repository is already cloned or if ECC skills/agents are already present in global folders.
- **Caveman:** Check if Caveman rules, skills, or instruction files already exist globally or inside local project folders.

> **Rule:** If a component is already installed and healthy, skip reinstallation, record its path, and proceed to verification.

---

## Phase 2: Component Installation & Verification

### 2.1 Attic (Codebase Indexing & Retrieval via MCP)
**Repository:** `https://github.com/aman-5/attic`

1. **Locate or Clone:**
   - If not already installed, confirm the base directory from Phase 0 and run:
     ```bash
     git clone https://github.com/aman-5/attic "<BASE_DIR>/attic"
     ```
2. **Build & Register MCP:**
   - Follow Attic's build/setup instructions inside `<BASE_DIR>/attic`.
   - Register Attic in the target AI environment's MCP configuration file without overwriting existing MCP servers.
3. **Verify Attic:**
   - Confirm the Attic MCP server starts without errors and exposes its resources/tools (`api_tool.list_resources`, repository maps, code-context retrieval, and live source retrieval).

---

### 2.2 ECC — Everything Claude Code (Skills, Agents & Workflows)
**Repository:** `https://github.com/affaan-m/ECC`

1. **Locate or Clone:**
   - If not already cloned, clone into the user-approved base directory:
     ```bash
     git clone https://github.com/affaan-m/ECC "<BASE_DIR>/ECC"
     ```
2. **Run Target-Appropriate Installer:**
   - Inspect available installer scripts (`install.ps1` on Windows, `install.sh` on Unix) and `--help` flags inside `<BASE_DIR>/ECC`.
   - Run the installer targeting the detected AI client(s) (e.g., `.\install.ps1 --profile full --target copilot`).
3. **Promote to Global Scope (Conflict-Safe):**
   - If the installer writes to a project-local directory inside `<BASE_DIR>/ECC` (such as `.github/skills` and `.github/agents`), copy those folders into the user's global AI configuration folder (e.g., `~/.copilot/skills/` and `~/.copilot/agents/`).
   - **Conflict Rule:** Preserve all existing user skills and agents. Never delete or overwrite custom user files.
4. **Verify ECC:**
   - Programmatically count the installed skills and agents in the global directory and verify that sample `SKILL.md` and `.agent.md` files are readable and non-empty.

---

### 2.3 Caveman (Token & Context Efficiency)
**Repository:** `https://github.com/JuliusBrussee/caveman`

> **Critical Installer Behavior:** The Caveman CLI (`npx -y github:JuliusBrussee/caveman`) writes project-level files (`.github/copilot-instructions.md`, `.clinerules/caveman.md`, `.cursor/rules/caveman.mdc`, `.windsurf/rules/caveman.md`) into the **current working directory** and has no native `--global` flag. **Never run it directly inside your `ECC` or `attic` repository folders.**

1. **Check & Clean Any Misplaced Project-Level Installs:**
   - Inspect `<BASE_DIR>/ECC` and `<BASE_DIR>/attic` for accidental Caveman artifacts (`.clinerules/caveman*`, `.cursor/rules/caveman*`, `.windsurf/rules/caveman*`, or `<!-- caveman:start -->` blocks appended to `.github/copilot-instructions.md`).
   - If found, back up and remove only the stray Caveman artifacts while keeping all ECC/Attic files intact.
2. **Stage & Install Globally via Temporary Directory:**
   - Create an isolated temporary staging folder (`$env:TEMP\caveman-stage` on Windows or `/tmp/caveman-stage` on Unix).
   - Run the installer inside that staging folder:
     ```bash
     npx -y github:JuliusBrussee/caveman -- --only copilot --with-init
     ```
   - Copy `$STAGE/.github/copilot-instructions.md` into the user's **global** instructions directory as `caveman.instructions.md` (e.g., `~/.copilot/instructions/caveman.instructions.md`), and copy any generated skill folders into `~/.copilot/skills/` without overwriting existing skills.
   - Delete the temporary staging folder.
3. **Verify Caveman:**
   - Confirm `~/.copilot/instructions/caveman.instructions.md` exists, contains the `<!-- caveman-begin -->` directives, and does not overwrite existing global instructions.

---

## Phase 3: Global Orchestration Wiring & Conflict Check

1. **Inspect Existing Global & App Instructions:**
   - Read any existing global instruction files (`~/.copilot/instructions/*.instructions.md`, `CLAUDE.md`, or Desktop **App instructions**).
   - **Conflict Check:** Check whether the user has custom rules such as `NO PLANNING`, `NEVER create worktree`, or `NEVER clone repository to different sandbox/path`. Ensure your orchestration file explicitly respects those constraints rather than forcing unsolicited `plan.md` files.
2. **Install Combined Routing Instructions:**
   - Create `~/.copilot/instructions/ecc-caveman-attic-integration.instructions.md` with YAML frontmatter (`applyTo: "**"`) so standalone clients (like GitHub Copilot Desktop under **Sessions → File-backed instructions**) automatically discover and load it alongside `caveman.instructions.md`.
   - Instruct the runtime to:
     - Route plain-English requests automatically without requiring slash commands.
     - Query **Attic MCP** first for workspace maps, symbols, and file retrieval.
     - Load relevant **ECC skills/agents** (e.g., `tdd-workflow`, architecture/security review) on demand.
     - Obey **Caveman** brevity rules and any user **App instructions**.
3. **Verify Final File Tree & UI Discovery:**
   - Confirm global folders (`skills/`, `agents/`, `instructions/`) and repositories in `<BASE_DIR>` are clean.
   - Restart the AI desktop client and verify under **Customize / Sessions → File-backed instructions** that both `caveman.instructions.md` and `ecc-caveman-attic-integration.instructions.md` are active.

---

## Phase 4: End-to-End Handoff Report

Once all automated checks pass, present a concise summary to the user containing:
1. Exact paths where repositories were cloned.
2. Counts of verified global skills, agents, and Attic MCP tools.
3. Exact paths of the global instruction files created.
4. A natural, plain-English validation prompt (without naming Attic, ECC, or Caveman) to verify live automatic routing.