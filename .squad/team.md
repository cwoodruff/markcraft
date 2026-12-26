# Squad Team

> markcraft

## Coordinator

| Name | Role | Notes |
|------|------|-------|
| Squad | Coordinator | Routes work, enforces handoffs and reviewer gates. |

## Members

| Name | Role | Charter | Status |
|------|------|---------|--------|
| Mal | Lead / Architect | `.squad/agents/mal/charter.md` | ✅ Active |
| Kaylee | Rust Editor UI Engineer | `.squad/agents/kaylee/charter.md` | ✅ Active |
| Inara | Rendering and Export Engineer | `.squad/agents/inara/charter.md` | ✅ Active |
| Wash | Platform and Integrations Engineer | `.squad/agents/wash/charter.md` | ✅ Active |
| Zoe | Test Engineer | `.squad/agents/zoe/charter.md` | ✅ Active |


## Built-in Support Agents

| Name | Role | Charter | Status |
|------|------|---------|--------|
| Scribe | Decision Merger | `.squad/agents/scribe/charter.md` | 📋 Silent |
| Ralph | Work Monitor | `.squad/agents/ralph/charter.md` | 🔄 Monitor |
| Rai | RAI Reviewer | `.squad/agents/rai/charter.md` | 🛡️ RAI |
| Fact Checker | Devil's Advocate & Verification Agent | `.squad/agents/fact-checker/charter.md` | 🔍 Verifier |

## Coding Agent

<!-- copilot-auto-assign: false -->

| Name | Role | Charter | Status |
|------|------|---------|--------|
| @copilot | Coding Agent | — | 🤖 Coding Agent |

### Capabilities

**🟢 Good fit — auto-route when enabled:**
- Bug fixes with clear reproduction steps
- Test coverage (adding missing tests, fixing flaky tests)
- Lint/format fixes and code style cleanup
- Dependency updates and version bumps
- Small isolated features with clear specs
- Boilerplate/scaffolding generation
- Documentation fixes and README updates

**🟡 Needs review — route to @copilot but flag for squad member PR review:**
- Medium features with clear specs and acceptance criteria
- Refactoring with existing test coverage
- API endpoint additions following established patterns
- Migration scripts with well-defined schemas

**🔴 Not suitable — route to squad member instead:**
- Architecture decisions and system design
- Multi-system integration requiring coordination
- Ambiguous requirements needing clarification
- Security-critical changes (auth, encryption, access control)
- Performance-critical paths requiring benchmarking
- Changes requiring cross-team discussion

## Project Context

- **Project:** markcraft
- **Created:** 2026-12-23
- **Purpose:** Desktop Markdown editor with formatted, source and side-by-side views, export to PDF, Word and HTML, and an optional AI assistant
- **Stack:** Rust (edition 2024), eframe/egui; Mermaid via merman; MathJax in the Boa JavaScript engine; vendored genpdf and printpdf
- **Platforms:** macOS, Windows, Linux; installers built by `.github/workflows/installers.yml`
- **Tests:** unit tests inside `src/*.rs`, run with `cargo test`
- **Casting:** Firefly (assumed default; the user did not choose a theme)
