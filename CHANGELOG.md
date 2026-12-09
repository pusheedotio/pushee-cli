# Changelog

The version comes from the `v<version>` release tag.

## 2.0.0

The CLI is rewritten in Rust, with the same commands, flags, output (table, JSON and YAML), exit codes, config files and keychain entries. Existing logins, contexts and scripts keep working.

- Install on macOS with Homebrew: `brew install pusheedotio/tap/pushee`. Release archives for macOS (arm64, x86_64), Linux (arm64, x86_64) and Windows (x86_64), each with a SHA-256 file.
- `--json` on every command: JSON output, one-line machine-readable errors on stderr (`{"error": {"code", "exit_code", "message", ...}}`), and no prompts.
- `--non-interactive` (or `PUSHEE_NON_INTERACTIVE=1`): never prompt or open a browser; destructive commands need `--yes`.
- `pushee api <METHOD> <path> [--data json|@file|-]`: call any REST endpoint.
- `pushee mcp config`: MCP client configuration for Claude Code, Claude Desktop and Cursor.
- Self-hosted Pushee: `pushee context create <name> --host https://push.example.com`, or `PUSHEE_HOST`.
- `pushee update` tells Homebrew users to run `brew upgrade pushee`.
- Flags need two dashes (`--yes`); the single-dash long form of 1.x (`-yes`) is no longer accepted.

## 1.0.0

- First release of the `pushee` command-line tool: sign in and switch projects and apps, send and test pushes, SMS and emails, manage subscribers, users, segments, templates, journeys, webhooks, imports and Live Activities, follow events live (`listen`, `watch`), `doctor`, shell completion and self-update.
