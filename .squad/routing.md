# Work Routing

How to decide who handles what.

## Routing Table

| Work Type | Route To | Examples |
|-----------|----------|----------|
| Architecture, scope, cross-cutting changes, issue triage, code review | Mal | Splitting `main.rs`, new dependencies, reviewing PRs |
| Editor UI and text editing | Kaylee | `main.rs`, `live.rs`, `extras.rs`, `edit.rs`, `find.rs`, `paste.rs`, `menu.rs`, `themes.rs`, `highlight.rs`, `spell.rs`, `titlecase.rs`, layout of `agent_panel.rs` |
| Rendering, export, print | Inara | `docmodel.rs`, `export*.rs`, `pdf_export.rs`, `docx_export.rs`, `print.rs`, `diagram.rs`, `math.rs`, `vendor/` |
| OS integration, assistant, git, packaging, CI | Wash | `agent.rs`, behavior of `agent_panel.rs`, `git.rs`, `instance.rs`, `macos_open.rs`, `default_app.rs`, `files.rs`, `packaging/`, `tools/`, `.github/workflows/`, `INSTALLERS.md` |
| Tests, regressions, edge cases, test review | Zoe | Unit tests in `src/`, reproducing bugs, checking fixes |
| README and feature docs | Owner of the feature | The export section goes to Inara |
| Responsible-AI and safety review | Rai | Changes to what the assistant can read or change |
| Verifying claims and references | Fact Checker | Release notes, README and `marketing/` claims |

Code changes are reviewed by Mal or Zoe, never by their author.

## Issue Routing

| Label | Action | Who |
|-------|--------|-----|
| `squad` | Triage: analyze issue, assign `squad:{member}` label | Mal (Lead) |
| `squad:{name}` | Pick up issue and complete the work | Named member |

### How Issue Assignment Works

1. When a GitHub issue gets the `squad` label, the **Lead** triages it — analyzing content, assigning the right `squad:{member}` label, and commenting with triage notes.
2. When a `squad:{member}` label is applied, that member picks up the issue in their next session.
3. Members can reassign by removing their label and adding another member's label.
4. The `squad` label is the "inbox" — untriaged issues waiting for Lead review.

## Rules

1. **Eager by default** — spawn all agents who could usefully start work, including anticipatory downstream work.
2. **Scribe always runs** after substantial work, always as `mode: "background"`. Never blocks.
3. **Quick facts → coordinator answers directly.** Don't spawn an agent for "what port does the server run on?"
4. **When two agents could handle it**, pick the one whose domain is the primary concern.
5. **"Team, ..." → fan-out.** Spawn all relevant agents in parallel as `mode: "background"`.
6. **Anticipate downstream work.** If a feature is being built, spawn the tester to write test cases from requirements simultaneously.
7. **Issue-labeled work** — when a `squad:{member}` label is applied to an issue, route to that member. The Lead handles all `squad` (base label) triage.

## Work Type → Agent

| Work Type | Primary | Secondary |
|-----------|---------|----------|
| Lead / Architect | Mal | — |
| Rust Editor UI Engineer | Kaylee | — |
| Rendering and Export Engineer | Inara | — |
| Platform and Integrations Engineer | Wash | — |
| Test Engineer | Zoe | — |
