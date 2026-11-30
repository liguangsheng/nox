# health-check

A small Nox project that checks whether its manifest is present and reports an
overall status. The default entrypoint uses `std/fs.nox` (`fs.exists`), so it
runs with the CLI's default read permission.

`src/checks.nox` also exports `env_or_default`, a separate environment probe for
embedders that grant `RuntimePermissions::environment`. The entrypoint does not
call it. The fallback logic is tested with explicit `option[str]` values and
needs no environment access.

## Layout

- `nox.toml` — project manifest.
- `src/checks.nox` — capability-bound helpers plus the pure decision helper.
- `src/main.nox` — entry point that checks for the manifest and prints status.
- `tests/checks_test.nox` — unit tests for the pure helpers (no capability grants needed).

## Run from scratch

From the project root (`examples/projects/health-check`):

```sh
# Build the CLI once at the repo root.
cargo build -p nox

# Type-check, run unit tests, and verify formatting in one command.
../../../target/debug/nox project check

# Run the manifest entrypoint; prints `health-check: ok`.
../../../target/debug/nox run

# The equivalent explicit entrypoint.
../../../target/debug/nox run src/main.nox
```

`nox project check` runs `check`, `test`, and `fmt --check` for every module
listed in `nox.toml`'s `[modules]` section, and reports a single summary.
