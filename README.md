<!-- Copyright (c) 2026 Interchouette-ITC -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

<div align="center">
  <img src="frontend/apps/www/src/assets/svg/app-icon-ot.svg" alt="OpenTrading" width="96" height="96">
  <h1>OpenTrading</h1>
  <p>Trading workstation for multi-exchange charting, technical analysis, and AI-assisted workflows — desktop or self-hosted.</p>
  <p>
    <a href="https://open-trading.ai">Website</a> ·
    <a href="https://demo.open-trading.ai">Live demo</a> ·
    <a href="https://open-trading.dev">Developers</a> ·
    <a href="https://docs.open-trading.dev">Docs</a> ·
    <a href="https://forum.open-trading.ai">Forum</a>
  </p>
</div>

> **Trading involves risk.** Outputs are not financial advice. Read the
> [risk disclaimer](legal/RISK_DISCLAIMER.md) before using the software.

## Try it

| I want to… | Start here |
| --- | --- |
| Click around without installing | [Hosted demo](https://demo.open-trading.ai) (legal gate on first visit) |
| Run the self-hosted stack | [Docker quick start](#get-started) |
| Install a desktop build | [Electron](desktop/electron/README.md) or [Tauri](desktop/tauri/README.md); see [release platforms](docs/RELEASING.md) |
| Build or contribute | [open-trading.dev](https://open-trading.dev) · [local development](docs/DEVELOPMENT.md) |

## Get started

For a local evaluation, install Docker, Docker Compose, and GNU Make, then run
these commands from the repository root. This builds the image locally and
may take some time. The defaults are **development-only**: change credentials
and configure the deployment before exposing it to an untrusted network.

```sh
test -f frontend/.env || cp frontend/.env.example frontend/.env
test -f backend/.env || touch backend/.env
make docker-run-dev
```

Open [http://localhost:8080](http://localhost:8080). In another terminal,
check `curl http://localhost:8080/api/health` and
`curl http://localhost:8080/trading/health`. Press Ctrl+C and run
`make docker-stop-dev` to stop the stack. The PostgreSQL volume persists;
**`make docker-clean-dev` deletes it and all its data**. First startup,
configuration, and troubleshooting: [local development](docs/DEVELOPMENT.md).

## How it fits together

The [Angular web app and NestJS API](frontend/README.md) talk to the
[Rust services](backend/README.md) and PostgREST; PostgreSQL stores
application data. [WASM bindings](wasm/README.md) power browser-side
indicators. [Electron](desktop/electron/README.md) and
[Tauri](desktop/tauri/README.md) are separate desktop shells. Some exchange
and AI features need external services or credentials.

## Documentation

| Guide | What it covers |
| --- | --- |
| [Docs site](https://docs.open-trading.dev) | Curated reference (get started, develop, MCP, security, releasing) |
| [Local development](docs/DEVELOPMENT.md) | Configuration, running services, troubleshooting |
| [Make commands](docs/MAKE.md) | Common targets, side effects, cleanup |
| [Database](docs/DATABASE.md) | Schema, persistent data, reset safety |
| [Frontend](frontend/README.md) / [backend](backend/README.md) | App and service development |
| [MCP tools](backend/crates/mcp/README.md) | MCP server and tool development |
| [Contributing](docs/CONTRIBUTING.md) | Prerequisites and validation |
| [Releasing](docs/RELEASING.md) / [changelog](docs/CHANGELOG.md) | Release workflow and images |
| [Security](docs/SECURITY.md) / [legal](legal/README.md) | Reporting, privacy, notices |

## License

OpenTrading is **source-available**, not OSI open source. See the
[Business Source License 1.1](LICENSE), including its Additional Use Grant
and change date. Third-party components retain their own licenses.
