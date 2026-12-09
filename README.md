# pushee CLI

Source of the `pushee` command-line tool. User docs: <https://pushee.io/docs/cli>. MIT licensed.

## Install

```bash
brew install pusheedotio/tap/pushee        # macOS (and Linux with Homebrew)
curl -fsSL https://raw.githubusercontent.com/pusheedotio/pushee-cli/main/scripts/install.sh | sh
```

Archives for macOS (arm64, x86_64), Linux (arm64, x86_64) and Windows (x86_64) are on the [releases page](https://github.com/pusheedotio/pushee-cli/releases), each with a `.sha256` file. `pushee update` replaces a script-installed binary in place; Homebrew installs are upgraded with `brew upgrade pushee`.

## Build

Rust 1.82+. Run everything from this directory.

```bash
cargo build --release        # target/release/pushee
cargo test                   # unit + integration tests
cargo fmt --check
cargo clippy --all-targets -- -D warnings
```

## Layout

```
src/main.rs           entry point: exit code
src/lib.rs            run(): parsing (clap derive), Ctrl-C, error printing, update hint
src/cli.rs            the command tree: commands, flags, aliases, help texts
src/app.rs            Env (everything outside the process, injectable for tests) and Ctx
                      (per command: config, credentials, clients, confirmations, rendering)
src/commands/         one module per area (send.rs, notifications.rs, resources.rs, listen.rs, ...)
src/api.rs            HTTP client: auth, GET retries, Retry-After, error parsing
src/config.rs         config.json, contexts, keychain backends and the 0600 credentials.json fallback
src/output.rs         table, JSON and YAML rendering (API key order kept)
src/error.rs          exit codes, human and --json error messages
src/complete.rs       shell completion scripts and `pushee __complete`
src/sse.rs            Server-Sent Events parser for `webhooks listen`
src/update.rs         GitHub release lookup, checksum check, binary replacement
tests/                integration tests against a mock HTTP server, tests/testdata/*.golden
scripts/install.sh    the install script
dist-workspace.toml   release config (cargo-dist)
.github/workflows/    ci.yml (fmt, clippy, tests on macOS and Linux), release.yml (dist)
```

Credentials live in the OS keychain: macOS Keychain via `/usr/bin/security`, the Secret Service via `secret-tool` on Linux, Windows Credential Manager, service `pushee-cli`, account `<context>/<token|rest_key>`. Without a keychain (or with `PUSHEE_KEYRING=file`) they go to `credentials.json` (mode 0600) in the config directory.

## Adding a resource command

1. Add the subcommand and its flags to `src/cli.rs` and route it in `commands::dispatch`.
2. Implement it in `src/commands/` with `rest_call(c, Method, &p(&["/resource/", &id]), query, body)` and render with `c.render_list` / `c.render_object` / `c.render_flat`; use `c.confirm(yes, ...)` for anything destructive (it refuses without `--yes` when there is no terminal or with `--json` / `--non-interactive`).
3. Return errors as they come: API errors map to exit codes. Use `usage(...)` for bad arguments and `exitf(code, ...)` for a specific code.
4. Add a case to `tests/rest_commands.rs`. `command_coverage` in `tests/agent.rs` fails until every leaf command appears in a test.
5. Document it in the public CLI docs.

Never print a token, REST key or `Authorization` header. The only secrets ever printed are a webhook signing secret right after it is created and, with `mcp config --with-key`, the REST key the user asked for.

## Tests

Tests run the real command tree against a mock HTTP server (`tests/common`), with an in-memory keychain, a fake clock and no network. Output that matters is compared with the golden files in `tests/testdata`. After an intended output change:

```bash
UPDATE_GOLDEN=1 cargo test
git diff tests/testdata
```

## Releasing

Releases are built by [cargo-dist](https://opensource.axo.dev/cargo-dist/) in `.github/workflows/release.yml` of `pusheedotio/pushee-cli` when a `v<semver>` tag is pushed:

1. Bump `version` in `Cargo.toml`, add a `CHANGELOG.md` entry, commit.
2. `dist plan` shows what will be built.
3. `git tag v2.1.0 && git push origin v2.1.0`.

The workflow builds the five archives, the shell installer and `sha256.sum`, creates the GitHub release and pushes `Formula/pushee.rb` to `pusheedotio/homebrew-tap` with the tap's deploy key (secret `HOMEBREW_TAP_DEPLOY_KEY`, see `publish-homebrew.yml`). `pushee update` and `install.sh` rely on the archive names `pushee-<target-triple>.tar.gz` (`.zip` on Windows) and the `.sha256` files, so keep them.

After editing `dist-workspace.toml`, run `dist generate` from the mirror checkout (in the monorepo it writes to the wrong `.github`; `uses: ./.github/workflows/publish-homebrew.yml` in `release.yml` was set by hand, hence `allow-dirty = ["ci"]`).
