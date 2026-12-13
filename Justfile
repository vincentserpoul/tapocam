# Default recipe: list all available recipes
default:
    @just --list

# One-time setup after cloning: install the git hooks
setup:
    prek install

hooks:
    prek run --all-files

fmt:
    cargo fmt --all

fmt-check:
    cargo fmt --all -- --check

# Same command as CI; lint levels live in Cargo.toml
clippy:
    cargo clippy --workspace --all-targets --all-features -- -D warnings

clippy-fix:
    cargo clippy --workspace --all-targets --all-features --fix --allow-dirty --allow-staged -- -D warnings

check:
    cargo check --workspace --all-targets

test:
    cargo nextest run --workspace

doc-check:
    RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --quiet

deny:
    cargo deny check

audit:
    cargo audit

machete:
    cargo machete

# One control-API call against the camera (password from .env), e.g.
# just probe getSdCardStatus '{"harddisk_manage":{"table":["hd_info"]}}'
probe METHOD PARAMS="{}" HOST="192.168.50.240":
    set -a && . ./.env && set +a && cargo run -q -p tapo --example probe -- {{ HOST }} {{ METHOD }} '{{ PARAMS }}'

# Run the hub against the camera (credentials from .env), serving web/dist
run:
    set -a && . ./.env && set +a && cargo run -p tapocam

web-install:
    cd web && npm ci

# Vite dev server with hot reload, proxying /api to `just run`
web-dev:
    cd web && npm run dev

web-build:
    cd web && npm run build

web-lint:
    cd web && npx biome check . && npx svelte-check --tsconfig ./tsconfig.app.json

dev: check clippy test

ci: fmt-check clippy test doc-check deny audit machete web-lint
