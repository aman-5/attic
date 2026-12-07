# Tri-System Integration & Orchestration Guide: Attic + ECC + Caveman

## 1. Architectural Overview

**Attic**, **ECC (Everything Claude Code)**, and **Caveman** serve three distinct, non-overlapping roles inside an AI development environment. Rather than replacing one another, they combine through your AI client's runtime context:

```
                       USER (Plain-English Request)
                                    │
                                    ▼
                     AI Client / Custom Agent Runtime
           (App Instructions + File-Backed Global Instructions)
                                    │
          ┌─────────────────────────┼─────────────────────────┐
          ▼                         ▼                         ▼
    ┌───────────┐             ┌───────────┐             ┌───────────┐
    │   ATTIC   │             │    ECC    │             │  CAVEMAN  │
    │   (MCP)   │             │ (Skills & │             │ (Context  │
    │           │             │  Agents)  │             │  Filter)  │
    └─────┬─────┘             └─────┬─────┘             └─────┬─────┘
          │                         │                         │
   Codebase Search,          Engineering Playbooks,    Terse Responses &
   Symbol Lookup &           TDD, Architecture,        Minimal Token
   File Retrieval            Security & Debugging      Overhead
          │                         │                         │
          └─────────────────────────┼─────────────────────────┘
                                    │
                                    ▼
                   Implementation, Testing & Verification
```

### Role Breakdown

| Layer | Component | Responsibility | Mechanism |
| :--- | :--- | :--- | :--- |
| **Memory & Retrieval** | **Attic** | Indexes repositories, resolves symbol relationships, and locates existing implementations before edits are made. | **MCP (Model Context Protocol)** server exposing live search, workspace mapping, and file retrieval tools. |
| **Execution & Expertise** | **ECC** | Provides structured engineering workflows (planning, TDD, debugging, security audits, refactoring, and framework patterns). | **Global Skills (`SKILL.md`)** and **Specialized Agents (`.agent.md`)** in `~/.copilot/skills/` and `~/.copilot/agents/`. |
| **Efficiency & Style** | **Caveman** | Eliminates filler text, prevents redundant file reads, and keeps responses concise and token-efficient. | **Global System Instructions** (`caveman.instructions.md` + App instructions) injected into every turn. |

---

## 2. How Automatic Routing Works (Zero Slash Commands)

Users should be able to describe goals in ordinary English (e.g., *"Find where form validation happens, check for edge-case bugs, and write unit tests"*) without memorizing slash commands like `/ecc:plan` or naming internal tools.

1. **Intent Classification & Proportionality:**
   - *Read-only explanation / review:* Query **Attic MCP** for context, apply relevant **ECC** analysis/testing skills, and reply concisely using **Caveman** rules—without creating unsolicited `plan.md` files or modifying repository files.
   - *Feature build / bug fix / refactor:* Combine **Attic** (locate target files & existing logic) + **ECC** (follow TDD, debugging, or framework conventions) + **Caveman** (concise execution & summary).
2. **On-Demand Skill Loading:** Load only the specific ECC skills or agents matching the task (e.g., `tdd-workflow` for test generation) rather than loading unrelated skills.
3. **Respect for User Environment Rules:** Always honor higher-priority user **App instructions** (such as working directly in the active repository/branch, avoiding git worktrees or sandbox clones, and skipping formal planning unless explicitly requested).

---

## 3. Production Global Orchestration Template

Save the following ruleset as `~/.copilot/instructions/ecc-caveman-attic-integration.instructions.md` (with `applyTo: "**"` frontmatter so GitHub Copilot Desktop loads it automatically under **Sessions → File-backed instructions** alongside `caveman.instructions.md`):

```markdown
---
applyTo: "**"
---
# Global Development Orchestration: Attic + ECC + Caveman

You are operating in GitHub Copilot Desktop with:
1. **Attic MCP** — Local workspace codebase indexing and retrieval.
2. **ECC (Everything Claude Code) Skills & Agents** — Engineering workflows, architecture, TDD, debugging, and security reviews.
3. **Caveman Guidance** — Terse, low-token, direct responses.

## Strict Routing & Proportionality Rules
- **Plain-English Only:** Never require slash commands (like `/ecc:plan`) or manual agent names.
- **Respect App Rules (No Unsolicited Planning):** Never create a `plan.md` or trigger multi-step autopilot planning unless the user explicitly approves a plan first.
- **Attic First for Codebase Queries:** When exploring an unfamiliar repository, finding symbols, or tracing component dependencies, call **Attic MCP** tools first before reading files manually.
- **ECC Skills on Demand:** Apply relevant ECC skills/agents when the task calls for engineering execution (architecture review, TDD/testing, debugging, security audit, or refactoring).
- **Caveman Brevity Always:** Follow `caveman.instructions.md` — strip conversational filler, intros, and repetitive summaries.
```

---

## 4. Multi-Client & Custom Agent Mapping

| Target Environment | Where to Place ECC | Where to Place Caveman & Routing | Where to Register Attic |
| :--- | :--- | :--- | :--- |
| **GitHub Copilot Desktop** | `~/.copilot/skills/` & `~/.copilot/agents/` | `~/.copilot/instructions/*.instructions.md` + **Sessions → App instructions** | Desktop MCP Settings / `~/.copilot/servers/` |
| **Claude Code** | `~/.claude/skills/` & `~/.claude/agents/` | `~/.claude/CLAUDE.md` | `~/.claude.json` or MCP settings |
| **Cursor / Windsurf / Cline** | Global or workspace skills directory | `.cursor/rules/`, `.windsurf/rules/`, or `.clinerules/` | IDE MCP server configuration |
| **Custom Agent Frameworks** | Point agent skill loader to the global `skills/` and `agents/` folders | Prepend the Master Global Instruction Template to the agent's system prompt | Attach Attic's stdio/SSE MCP server to the agent's tool registry |

> **Important Note on CLI Hooks:** Background shell hooks in ECC and Caveman are built for terminal CLI runtimes (such as Claude Code or Copilot CLI). GUI desktop clients and custom agents still execute all **skills, agents, file-backed instructions, and MCP tools**, even when CLI session hooks do not run.

---

## 5. How to Verify All Three Systems Without Cheating the Test

Do **not** mention `"Attic"`, `"ECC"`, or `"Caveman"` in your test prompt—naming them only tests explicit instruction following rather than automatic routing. Instead, run a natural, read-only engineering prompt in a new session:

> *"Find where form validation happens in this codebase, check if there are any edge-case bugs, and write unit tests for it, don't update the code just write in an HTML file."*

### Concrete Verification Signals

1. **Attic MCP (Tool Activity Log):**
   - Look for `api_tool.list_resources` loading **Attic** and inline Attic tool steps performing workspace mapping, symbol search, and source retrieval.
2. **ECC Skills & Engineering Depth (Behavior & Skill Invocation):**
   - Check that relevant ECC skills (such as `tdd-workflow`) are used to structure behavioral test cases, existing test suites (e.g., Jest `npm test`) are run for baseline verification, and real boundary bugs are identified with file and line anchors.
3. **Caveman & App Rules (Output Style & Safety):**
   - Confirm zero production files or runnable test files were modified, no unsolicited `plan.md` was left behind, chat responses remain terse and filler-free, and generated documentation/code blocks remain clean and complete.