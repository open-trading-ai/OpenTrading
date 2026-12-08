<!-- Copyright (c) 2026 Interchouette-ITC -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Local development

[Documentation home](README.md) · [Make commands](MAKE.md) · [Database](DATABASE.md)

## Two local stacks — pick one

There are **two** ways to run the product locally. Do **not** run Complete Docker
and Hybrid host apps at the same time.

| Stack | When | Browser UI | What runs |
| --- | --- | --- | --- |
| **Hybrid** | Day-to-day coding (Angular, NestJS, Rust) | [localhost:4200](http://localhost:4200) | SQL + PostgREST in Docker; apps on the host |
| **Complete Docker** | Try / evaluate with minimal host tooling | [localhost:8080](http://localhost:8080) | One Compose app container |

**Hybrid shortcut (sometimes called apps only)** is not a third stack. When
Postgres and PostgREST are already up from an earlier Hybrid session, start only
the three host apps again. Same Hybrid stack → same UI **`:4200`**.

- **`:4200`** — Angular on the host (Hybrid and the Hybrid shortcut).
- **`:8080`** — nginx inside the Complete Docker container only.
- Hybrid data: Postgres **`:5433`**, PostgREST **`:2345`**. Host APIs: Rust
  **`:2000`**, Nest **`:3000`**. Complete Docker health goes through
  `:8080/...`, not those host ports.

SQL and PostgREST start only when you run them. They do **not** restart on
machine boot.

```mermaid
flowchart TB
  subgraph hybrid [Hybrid_UI_4200]
    angular[Angular_host]
    nest[Nest_host_3000]
    rust[Rust_host_2000]
    sql[Postgres_5433]
    rest[PostgREST_2345]
    angular --> nest --> rust
    rust --> sql
    nest --> rest
  end

  subgraph docker [CompleteDocker_UI_8080]
    allInOne[nginx_Nest_Rust_DB]
  end

  cold[make_docker_run] --> hybrid
  warm[data_already_up] --> hybrid
  evalCmd[make_docker_run_dev] --> docker
```

`make docker-run` starts Hybrid **data only**. `make docker-run-dev` starts the
**Complete Docker** app. They are not interchangeable. The developer site and
docs render this as a visual diagram (not a monospace dump).

---

## Hybrid (recommended for code)

### Before you start

Install **Node.js 24 and npm**, **Rust via rustup** (toolchain in
`backend/rust-toolchain.toml`), **Docker with Compose**, and **GNU Make**.
Access to the
[product repository](https://github.com/open-trading-ai/OpenTrading) is
required.

```sh
git clone https://github.com/open-trading-ai/OpenTrading.git
cd OpenTrading
```

### Environment

```sh
test -f frontend/.env || cp frontend/.env.example frontend/.env
test -f backend/.env || touch backend/.env
```

Put the Hybrid database settings in `backend/.env` (Rust will not start without
them):

```dotenv
POSTGRES_HOST=localhost
POSTGRES_PORT=5433
POSTGRES_NAME=open_trading
POSTGRES_USER_API=rust_api
POSTGRES_PASSWORD_API=dev-secret-rust-api
POSTGRES_SSLMODE=disable
```

These match the Hybrid SQL image defaults. Do not commit credentials. Details:
[backend configuration](../backend/README.md).

### 1. Data services (Docker)

**One-shot (recommended):** recreate PostgreSQL and PostgREST detached. This is
**not** the workstation UI.

```sh
make docker-run
```

Expect Postgres on `5433` and PostgREST on `2345`. Stop later with
`make docker-stop`.

The separate SQL service uses an anonymous Docker volume: `make docker-run`
recreates its container and does **not** automatically reattach the old volume.
Back up or manage that data before recreating. This differs from Complete
Docker's named volume.

**Piecewise (same outcome):** when the SQL image or `docker/init.sql` changed,
or you prefer separate terminals:

```sh
make docker-build-sql
make docker-run-sql
```

In another terminal, after Postgres is ready:

```sh
make docker-run-rest
```

Those `up` targets stay in the foreground unless you use `make docker-run`.

### 2. Host apps (three terminals)

Leave each process running in its own terminal.

**Terminal 1 — Rust API (`:2000`)**

```sh
make run
```

**Terminal 2 — NestJS (`:3000`)**

```sh
cd frontend
npm ci
npm run start:api
```

**Terminal 3 — Angular (`:4200`)**

```sh
cd frontend
npm run start:www
```

`make run` builds MCP and runs the Rust API in the foreground. Frontend details:
[frontend guide](../frontend/README.md).

### 3. Verify

Open [localhost:4200](http://localhost:4200).

```sh
curl --fail --show-error http://localhost:3000/api/health
curl --fail --show-error http://localhost:2000/health
```

| Local address | Purpose |
| --- | --- |
| `localhost:4200` | Angular workstation |
| `localhost:3000` | NestJS application API |
| `localhost:2000` | Rust API |
| `localhost:5433` | PostgreSQL |
| `localhost:2345` | PostgREST |

Stop host processes with `Ctrl+C`. Stop data with `make docker-stop` (not a
volume-cleanup target).

### Hybrid shortcut (data already up)

When `open-trading-sql` and `open-trading-postgrest-dev` are already healthy,
skip data startup and run only the three host commands above. Browser remains
[localhost:4200](http://localhost:4200).

---

## Complete Docker (evaluate)

Install Docker with the Compose plugin and GNU Make. From the repository root:

```sh
test -f frontend/.env || cp frontend/.env.example frontend/.env
test -f backend/.env || touch backend/.env
make docker-run-dev
```

Compose needs both environment files, even when empty. Open
[localhost:8080](http://localhost:8080).

```sh
curl --fail --show-error http://localhost:8080/api/health
curl --fail --show-error http://localhost:8080/trading/health
```

| Check | Command / URL |
| --- | --- |
| Workstation | [http://localhost:8080](http://localhost:8080) |
| Nest health | `curl --fail http://localhost:8080/api/health` |
| Rust health | `curl --fail http://localhost:8080/trading/health` |
| MCP HTTP | [http://127.0.0.1:8181](http://127.0.0.1:8181) |

Foreground mode shows logs; background: `make docker-run-dev-detached`. Stop
with `make docker-stop-dev` (keeps the named volume).
**`make docker-clean-dev` deletes the volume.**

See [frontend configuration](../frontend/.env.example),
[backend configuration](../backend/README.md),
[Compose settings](../docker/docker-compose.app.yml), and
[Database](DATABASE.md). Bundled passwords and session secrets are development
defaults, not a public deployment.

---

## Desktop shells

See the [Electron](../desktop/electron/README.md) and
[Tauri](../desktop/tauri/README.md) guides. Start Hybrid data services first.
[Contributing](CONTRIBUTING.md) covers checks and CI prerequisites.
[Make commands](MAKE.md) lists every common target with ports.
