<!-- Copyright (c) 2026 Interchouette-ITC -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

<div align="center">
  <img src="../frontend/apps/www/src/assets/svg/app-icon-ot.svg" alt="OpenTrading" width="96" height="96">
  <h1>OpenTrading</h1>
  <p>Trading workstation for multi-exchange charting, technical analysis, and AI-assisted workflows — desktop or self-hosted.</p>
  <p>
    <a href="https://open-trading.ai">Website</a> ·
    <a href="https://demo.open-trading.ai">Live demo</a> ·
    <a href="https://open-trading.dev">Developers</a> ·
    <a href="https://docs.open-trading.dev">Docs</a> ·
    <a href="https://forum.open-trading.ai">Forum</a>
  </p>
  <p>
    <a href="#get-started">Get started</a> ·
    <a href="DEVELOPMENT.md">Develop</a> ·
    <a href="#documentation">Documentation</a> ·
    <a href="RELEASING.md">Releases</a>
  </p>
</div>

> **Trading involves risk.** Outputs are not financial advice. Read the
> [risk disclaimer](../legal/RISK_DISCLAIMER.md) before using the software.

The repository root [README](../README.md) is the public landing page. This
folder holds the in-repo guides below.

## Choose how to run it

| I want to… | Start here |
| --- | --- |
| Try without installing | [Hosted demo](https://demo.open-trading.ai) |
| Run the self-hosted application | [Docker quick start](#get-started) |
| Install a desktop application | [Electron](../desktop/electron/README.md) or [Tauri](../desktop/tauri/README.md); see [release platforms](RELEASING.md) |
| Work on the web application or APIs | [Local development](DEVELOPMENT.md) and [frontend guide](../frontend/README.md) |
| Understand the database and upgrades | [Database guide](DATABASE.md) |

## Get started

For a local evaluation, install Docker, Docker Compose and GNU Make, then run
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
**`make docker-clean-dev` deletes it and all its data**. The first startup,
configuration, troubleshooting and background mode are covered in
[local development](DEVELOPMENT.md).

## How it fits together

The [Angular web app and NestJS API](../frontend/README.md) communicate with
the [Rust services](../backend/README.md) and PostgREST; PostgreSQL stores
application data. [WASM bindings](../wasm/README.md) provide browser-side
indicator calculations. [Electron](../desktop/electron/README.md) and
[Tauri](../desktop/tauri/README.md) are separate desktop shells. Some
exchange and AI features require external services or credentials.

## Documentation

| Guide | What it covers |
| --- | --- |
| [Public docs site](https://docs.open-trading.dev) | Curated reference for get started, develop, MCP, security, releasing |
| [Local development](DEVELOPMENT.md) | Configuration, running services and troubleshooting |
| [Make command guide](MAKE.md) | Common commands, side effects and cleanup |
| [Database](DATABASE.md) | Fresh schema, persistent data and reset safety |
| [Frontend](../frontend/README.md) / [backend](../backend/README.md) | Application development and service configuration |
| [WASM](../wasm/README.md) | Browser bindings and rebuilding the package |
| [Electron](../desktop/electron/README.md) / [Tauri](../desktop/tauri/README.md) | Desktop development and packaging |
| [MCP tools](../backend/crates/mcp/README.md) | MCP server and tool development |
| [Contributing and CI](CONTRIBUTING.md) | Prerequisites and validation |
| [Releasing](RELEASING.md) / [changelog](CHANGELOG.md) | Release workflow, images and changes |
| [Security](SECURITY.md) / [legal](../legal/README.md) | Reporting, privacy and notices |

## License

OpenTrading is **source-available**, not OSI open source. See the
[Business Source License 1.1](../LICENSE), including its Additional Use Grant
and change date. Third-party components retain their own licenses.
