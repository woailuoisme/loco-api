# Loco API - Task Runner (Justfile)
# Run `just` or `just --list` to view all available commands
set shell := ["bash", "-euo", "pipefail", "-c"]
set dotenv-load := true

app_port := env("APP_PORT", "5150")

default:
    @just --list

# Release port usage (defaults to APP_PORT=5150, e.g. `just kill-port 8080`)
kill-port port=app_port:
    @pids="$(lsof -ti:{{port}} || true)"; if [ -n "$pids" ]; then kill -9 $pids; fi

# ------------------------------------------------------------------------------
# Development & Service
# ------------------------------------------------------------------------------

# Start the application server
dev *args:
    cargo loco start --no-banner {{args}}

# Start with file watching and auto-restart
watch *args:
    cargo loco watch --no-banner {{args}}

# Build release binary and start the server (ideal for benchmarks and perf testing)
start-release *args: build
    ./target/release/locos start --no-banner {{args}}

# Build release binary and start server in production mode
prod *args: build
    LOCO_ENV=production ./target/release/locos start --no-banner {{args}}

# Print all registered HTTP routes
routes:
    cargo loco routes

# Diagnose system dependencies, database and cache connectivity
doctor *args:
    cargo loco doctor {{args}}

# ------------------------------------------------------------------------------
# Dependencies
# ------------------------------------------------------------------------------

# Show outdated direct dependencies
outdated:
    cargo outdated -d 1

# Upgrade dependencies (defaults to dry-run; pass flags such as `--incompatible` to apply)
upgrade *args="--dry-run --incompatible":
    cargo upgrade {{args}}

# ------------------------------------------------------------------------------
# Database Operations
# ------------------------------------------------------------------------------

# Apply pending database migrations
migrate:
    cargo loco db migrate

# Show database migration status
db-status:
    cargo loco db status

# Rollback migrations
rollback *args:
    cargo loco db rollback {{args}}

# Reset database (truncate/drop, recreate, and migrate)
db-reset:
    cargo loco db reset

# Seed database with initial fixtures
db-seed:
    cargo loco db seed

# Regenerate Sea-ORM entities from the live database schema
db-entities:
    cargo loco db entities

# ------------------------------------------------------------------------------
# Quality & CI Gates
# ------------------------------------------------------------------------------

# Format code with rustfmt
fmt:
    cargo fmt --all

# Check code format without modifying files
fmt-check:
    cargo fmt --all -- --check

# Run clippy linter across app and migration crates
lint:
    cargo clippy --all-targets -- -D warnings
    cargo clippy --manifest-path migration/Cargo.toml --all-targets -- -D warnings

# Run test suites (nextest uses -j 1 so DB tests do not race across processes)
test *args:
    @if command -v cargo-nextest >/dev/null 2>&1; then \
        LOCO_ENV=test cargo nextest run --no-fail-fast -j 1 {{args}}; \
    else \
        LOCO_ENV=test cargo test {{args}}; \
    fi

# Build optimized release binary (target/release/locos)
build:
    cargo build --release --bin locos

# Complete quality gate: format check, lint, and test
check: fmt-check lint test

# ------------------------------------------------------------------------------
# Benchmark
# ------------------------------------------------------------------------------

# Load test with wrk
wrk path="/livez" *args="":
    wrk -t4 -c200 -d30s --latency {{args}} "http://localhost:{{app_port}}{{path}}"

# Load test with oha
oha path="/livez" *args="":
    oha -z 30s -c 200 --latency-correction {{args}} "http://localhost:{{app_port}}{{path}}"

# ------------------------------------------------------------------------------
# Maintenance & Cleanup
# ------------------------------------------------------------------------------

# Sweep stale target artifacts (pass `true` as second arg to also wipe debug incremental cache)
sweep maxsize="2000" clean_inc="false":
    @if command -v cargo-sweep >/dev/null 2>&1; then \
        cargo sweep --maxsize {{maxsize}}; \
    else \
        echo "cargo-sweep not installed. Run: cargo install cargo-sweep"; \
    fi
    @if [ "{{clean_inc}}" = "true" ]; then rm -rf target/debug/incremental; fi
    @echo "target directory cleaned"
