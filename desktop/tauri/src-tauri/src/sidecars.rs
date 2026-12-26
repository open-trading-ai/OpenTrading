// Copyright (c) 2026 Interchouette-ITC
// SPDX-License-Identifier: BUSL-1.1

//! Spawns and health-checks Nest / Rust / PostgREST sidecars.
//! Dev: Docker Postgres `:5433`. Packaged: embedded Postgres `:15433`.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

use crate::env_config::{
    configured_feedback_env_keys, configured_llm_env_keys, load_backend_env,
    pick_feedback_env_vars, pick_llm_env_vars, pick_sidecar_env_vars,
};
use crate::postgres_sidecar::PostgresSidecar;

pub const NEST_PORT: u16 = 3000;
pub const RUST_PORT: u16 = 2000;
pub const PGRST_PORT: u16 = 2345;
pub const POSTGRES_PORT_DOCKER: u16 = 5433;
pub const POSTGRES_PORT_EMBEDDED: u16 = 15433;

const SIDECAR_PROBE_INTERVAL_MS: u64 = 250;
const SIDECAR_READY_TIMEOUT_MS: u64 = 60_000;
const SIDECAR_PROBE_REQUEST_MS: u64 = 2_000;

const PGRST_JWT_SECRET: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const PGRST_DB_PASSWORD: &str = "dev-secret-postgrest";
const DEFAULT_SESSION_SECRET: &str = "dev-secret-change-me";

fn bin_name(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

struct HealthCheck {
    label: &'static str,
    url: &'static str,
}

const HEALTH_CHECKS: &[HealthCheck] = &[
    HealthCheck {
        label: "nest-api",
        url: "http://127.0.0.1:3000/api/health",
    },
    HealthCheck {
        label: "rust-api",
        url: "http://127.0.0.1:2000/health",
    },
    HealthCheck {
        label: "postgrest",
        url: "http://127.0.0.1:2345/",
    },
];

/// Owns spawned sidecar child processes and optional embedded Postgres.
pub struct SidecarManager {
    children: Vec<Child>,
    postgres: Option<PostgresSidecar>,
}

impl SidecarManager {
    /// Creates an empty manager (no processes yet).
    pub fn new() -> Self {
        Self {
            children: Vec::new(),
            postgres: None,
        }
    }

    /// Kills all tracked sidecar processes and stops embedded Postgres.
    pub fn kill_all(&mut self) {
        for child in &mut self.children {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.children.clear();
        if let Some(mut pg) = self.postgres.take() {
            pg.stop();
        }
    }
}

impl Drop for SidecarManager {
    fn drop(&mut self) {
        self.kill_all();
    }
}

/// Shared paths used when resolving sidecar binaries and Nest dist.
pub struct SidecarPaths {
    pub packaged: bool,
    pub repo_root: PathBuf,
    pub resources_dir: PathBuf,
    pub user_data_dir: PathBuf,
}

impl SidecarPaths {
    /// True when the running binary is not under `src-tauri/target` (dev).
    pub fn detect_packaged() -> bool {
        if std::env::var_os("OT_DESKTOP_DEV").is_some() {
            return false;
        }
        std::env::current_exe()
            .ok()
            .map(|exe| {
                let s = exe.to_string_lossy();
                !s.contains("src-tauri/target") && !s.contains(r"src-tauri\target")
            })
            .unwrap_or(false)
    }

    /// Resolves paths for `tauri dev` (repo checkout).
    pub fn from_manifest() -> Self {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let repo_root = manifest
            .join("../../..")
            .canonicalize()
            .unwrap_or_else(|_| manifest.join("../../.."));
        let resources_dir = repo_root.join("desktop/electron");
        let user_data_dir = std::env::temp_dir().join("open-trading-tauri-dev");
        Self {
            packaged: false,
            repo_root,
            resources_dir,
            user_data_dir,
        }
    }

    /// Resolves paths from the running app (packaged uses resource + app data dirs).
    pub fn from_app(app: &AppHandle) -> Result<Self, String> {
        let packaged = Self::detect_packaged();
        if !packaged {
            return Ok(Self::from_manifest());
        }
        let resources_dir = app
            .path()
            .resource_dir()
            .map_err(|e| format!("resource_dir: {e}"))?;
        let user_data_dir = app
            .path()
            .app_data_dir()
            .map_err(|e| format!("app_data_dir: {e}"))?;
        fs::create_dir_all(&user_data_dir).map_err(|e| e.to_string())?;
        Ok(Self {
            packaged: true,
            repo_root: resources_dir.clone(),
            resources_dir,
            user_data_dir,
        })
    }

    fn postgres_port(&self) -> u16 {
        if self.packaged {
            POSTGRES_PORT_EMBEDDED
        } else {
            POSTGRES_PORT_DOCKER
        }
    }

    fn binaries_dir(&self) -> PathBuf {
        self.resources_dir.join("binaries")
    }

    fn staged_binary(&self, name: &str) -> Option<PathBuf> {
        let path = self.binaries_dir().join(bin_name(name));
        if path.is_file() {
            Some(path)
        } else {
            None
        }
    }

    fn rust_api_binary(&self) -> PathBuf {
        if let Some(staged) = self.staged_binary("open-trading-api") {
            return staged;
        }
        let debug = self.repo_root.join("backend/target/debug/open-trading-api");
        if debug.is_file() {
            return debug;
        }
        self.repo_root
            .join("backend/target/release")
            .join(bin_name("open-trading-api"))
    }

    fn mcp_binary(&self) -> PathBuf {
        if let Some(staged) = self.staged_binary("open-trading-mcp") {
            return staged;
        }
        let debug = self.repo_root.join("backend/target/debug/open-trading-mcp");
        if debug.is_file() {
            return debug;
        }
        self.repo_root
            .join("backend/target/release")
            .join(bin_name("open-trading-mcp"))
    }

    fn postgrest_binary(&self) -> Option<PathBuf> {
        self.staged_binary("postgrest")
    }

    fn node_binary(&self) -> PathBuf {
        if let Some(staged) = self.staged_binary("node") {
            return staged;
        }
        PathBuf::from("node")
    }

    fn nest_api_dir(&self) -> PathBuf {
        if self.packaged {
            self.resources_dir.join("nest-api")
        } else {
            self.repo_root.join("frontend/dist/apps/api")
        }
    }

    fn backend_dir(&self) -> PathBuf {
        if self.packaged {
            self.user_data_dir.clone()
        } else {
            self.repo_root.join("backend")
        }
    }

    fn backend_env_hint(&self) -> PathBuf {
        if self.packaged {
            self.resources_dir.join("backend.env")
        } else {
            self.repo_root.join("backend/.env")
        }
    }
}

fn session_secret() -> String {
    std::env::var("SESSION_SECRET").unwrap_or_else(|_| DEFAULT_SESSION_SECRET.to_string())
}

fn mcp_enabled_from_env(backend_env: &HashMap<String, String>) -> bool {
    match backend_env.get("MCP_ENABLED") {
        None => true,
        Some(raw) if raw.trim().is_empty() => true,
        Some(raw) => {
            let normalized = raw.trim();
            normalized != "0" && !normalized.eq_ignore_ascii_case("false")
        }
    }
}

fn inherit_env() -> HashMap<String, String> {
    std::env::vars().collect()
}

fn pipe_child_logs(label: &'static str, child: &mut Child) {
    if let Some(stdout) = child.stdout.take() {
        thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                println!("[{label}] {line}");
            }
        });
    }
    if let Some(stderr) = child.stderr.take() {
        thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                eprintln!("[{label}] {line}");
            }
        });
    }
}

fn spawn_labeled(
    manager: &mut SidecarManager,
    label: &'static str,
    mut command: Command,
) -> Result<(), String> {
    command.stdin(Stdio::null());
    command.stdout(Stdio::piped());
    command.stderr(Stdio::piped());
    match command.spawn() {
        Ok(mut child) => {
            pipe_child_logs(label, &mut child);
            manager.children.push(child);
            Ok(())
        }
        Err(err) => {
            let msg = format!("[{label}] spawn failed: {err}");
            eprintln!("{msg}");
            Err(msg)
        }
    }
}

fn start_postgrest(manager: &mut SidecarManager, paths: &SidecarPaths) -> Result<(), String> {
    let Some(bin) = paths.postgrest_binary() else {
        if paths.packaged {
            return Err("Bundled PostgREST binary not found".into());
        }
        println!(
            "[postgrest] Using external PostgREST on port {PGRST_PORT} (make docker-run-rest)"
        );
        return Ok(());
    };
    let db_uri = format!(
        "postgres://authenticator:{PGRST_DB_PASSWORD}@127.0.0.1:{}/open_trading",
        paths.postgres_port()
    );
    let mut env = inherit_env();
    env.insert("PGRST_DB_URI".into(), db_uri);
    env.insert("PGRST_DB_SCHEMA".into(), "public".into());
    env.insert("PGRST_DB_ANON_ROLE".into(), "web_user".into());
    env.insert("PGRST_JWT_SECRET".into(), PGRST_JWT_SECRET.into());
    env.insert("PGRST_SERVER_PORT".into(), PGRST_PORT.to_string());
    let mut cmd = Command::new(&bin);
    cmd.envs(env);
    spawn_labeled(manager, "postgrest", cmd)
}

fn build_rust_api_env(paths: &SidecarPaths) -> HashMap<String, String> {
    let backend = load_backend_env(&paths.backend_env_hint());
    let llm_env = pick_llm_env_vars(&backend.vars);
    let sidecar_env = pick_sidecar_env_vars(&backend.vars);
    let feedback_env = pick_feedback_env_vars(&backend.vars);
    let mcp_bin = paths.mcp_binary();
    let mcp_enabled = mcp_enabled_from_env(&backend.vars);
    let mcp_bin_exists = mcp_bin.is_file();

    if let Some(env_path) = &backend.path {
        let llm_keys = configured_llm_env_keys(&backend.vars);
        let demo = llm_env
            .get("LLM_DEMO_KEYS_ENABLED")
            .map(String::as_str)
            .unwrap_or("(unset)");
        let is_set = |key: &str| {
            llm_env
                .get(key)
                .map(|v| !v.trim().is_empty())
                .unwrap_or(false)
        };
        let groq_set = is_set("GROQ_API_KEY");
        let zai_set = is_set("ZAI_API_KEY");
        println!(
            "[rust-api] Loaded {} LLM vars from {}{}",
            llm_keys.len(),
            env_path.display(),
            if llm_keys.is_empty() {
                String::new()
            } else {
                format!(" ({})", llm_keys.join(", "))
            }
        );
        println!(
            "[rust-api] LLM_DEMO_KEYS_ENABLED={demo}, GROQ_API_KEY={}, ZAI_API_KEY={}",
            if groq_set { "(set)" } else { "(unset)" },
            if zai_set { "(set)" } else { "(unset)" }
        );
        let feedback_keys = configured_feedback_env_keys(&backend.vars);
        if feedback_keys.len() != 2 {
            println!("[rust-api] Slack feedback not configured");
        }
    } else {
        println!(
            "[rust-api] No backend .env found; LLM demo keys must be in shell env or LLM Settings"
        );
    }
    println!(
        "[rust-api] MCP_ENABLED={mcp_enabled}, MCP_BIN={} ({})",
        mcp_bin.display(),
        if mcp_bin_exists { "exists" } else { "missing" }
    );

    let mut env = inherit_env();
    env.extend(llm_env);
    env.extend(sidecar_env);
    env.extend(feedback_env);
    env.insert("SESSION_SECRET".into(), session_secret());
    env.insert("POSTGRES_HOST".into(), "127.0.0.1".into());
    env.insert("POSTGRES_PORT".into(), paths.postgres_port().to_string());
    env.insert("POSTGRES_NAME".into(), "open_trading".into());
    env.insert("POSTGRES_USER_API".into(), "rust_api".into());
    env.insert("POSTGRES_PASSWORD_API".into(), "dev-secret-rust-api".into());
    env.insert("ADDR".into(), "127.0.0.1".into());
    env.insert("PORT".into(), RUST_PORT.to_string());
    env.insert(
        "MCP_ENABLED".into(),
        if mcp_enabled { "true" } else { "false" }.into(),
    );
    if mcp_enabled {
        env.insert("MCP_BIN".into(), mcp_bin.to_string_lossy().into_owned());
    }
    env
}

fn start_rust_api(manager: &mut SidecarManager, paths: &SidecarPaths) -> Result<(), String> {
    let bin = paths.rust_api_binary();
    if !bin.is_file() {
        let msg = format!(
            "Rust API binary not found: {}. Run: make tauri-dev (builds open-trading-api)",
            bin.display()
        );
        eprintln!("{msg}");
        return Err(msg);
    }
    println!("[rust-api] Spawning {}", bin.display());
    let mut cmd = Command::new(&bin);
    cmd.envs(build_rust_api_env(paths));
    let backend = paths.backend_dir();
    if backend.is_dir() {
        cmd.current_dir(backend);
    }
    spawn_labeled(manager, "rust-api", cmd)
}

fn start_nest_api(manager: &mut SidecarManager, paths: &SidecarPaths) -> Result<(), String> {
    let cwd = paths.nest_api_dir();
    let main_js = cwd.join("main.js");
    if !main_js.is_file() {
        let msg = format!(
            "Nest API build not found: {}. Run: make tauri-build-frontend",
            main_js.display()
        );
        eprintln!("{msg}");
        return Err(msg);
    }
    let mut env = inherit_env();
    env.insert("SESSION_SECRET".into(), session_secret());
    env.insert("COOKIE_SECURE".into(), "false".into());
    env.insert("COOKIE_SAME_SITE".into(), "false".into());
    env.insert("PORT".into(), NEST_PORT.to_string());
    env.insert(
        "RUST_BACKEND_URL".into(),
        format!("http://127.0.0.1:{RUST_PORT}"),
    );
    env.insert("PGRST_URL".into(), format!("http://127.0.0.1:{PGRST_PORT}"));
    env.insert("NODE_ENV".into(), "production".into());

    let node = paths.node_binary();
    let mut cmd = Command::new(&node);
    cmd.arg(&main_js);
    cmd.current_dir(&cwd);
    cmd.envs(env);
    spawn_labeled(manager, "nest-api", cmd)
}

fn probe_http(url: &str) -> bool {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_millis(SIDECAR_PROBE_REQUEST_MS)))
        .timeout_connect(Some(Duration::from_millis(SIDECAR_PROBE_REQUEST_MS)))
        .build()
        .into();
    match agent.get(url).call() {
        Ok(resp) => (200..400).contains(&resp.status().as_u16()),
        Err(_) => false,
    }
}

fn health_already_ok(label: &str) -> bool {
    HEALTH_CHECKS
        .iter()
        .find(|c| c.label == label)
        .map(|c| probe_http(c.url))
        .unwrap_or(false)
}

/// Polls Nest / Rust / PostgREST health endpoints until ready or timeout.
pub fn wait_for_sidecars(on_status: &dyn Fn(&str)) -> Result<(), String> {
    let mut pending: HashSet<&str> = HEALTH_CHECKS.iter().map(|c| c.label).collect();
    let deadline = Instant::now() + Duration::from_millis(SIDECAR_READY_TIMEOUT_MS);
    let started = Instant::now();
    let mut last_pending_log = Instant::now()
        .checked_sub(Duration::from_secs(5))
        .unwrap_or_else(Instant::now);

    while !pending.is_empty() {
        if Instant::now() >= deadline {
            let left: Vec<&str> = pending.iter().copied().collect();
            return Err(format!(
                "Timed out waiting for sidecars: {}",
                left.join(", ")
            ));
        }
        for check in HEALTH_CHECKS {
            if !pending.contains(check.label) {
                continue;
            }
            on_status(&format!("Starting {}…", check.label));
            if probe_http(check.url) {
                pending.remove(check.label);
                println!(
                    "[startup] {} is ready ({}s)",
                    check.label,
                    started.elapsed().as_secs()
                );
            }
        }
        if !pending.is_empty() {
            if last_pending_log.elapsed() >= Duration::from_secs(5) {
                let left: Vec<&str> = pending.iter().copied().collect();
                println!(
                    "[startup] still waiting for: {} ({}s)",
                    left.join(", "),
                    started.elapsed().as_secs()
                );
                last_pending_log = Instant::now();
            }
            thread::sleep(Duration::from_millis(SIDECAR_PROBE_INTERVAL_MS));
        }
    }
    Ok(())
}

/// Starts PostgREST, Rust API, and Nest; packaged mode starts embedded Postgres first.
pub fn start_all_sidecars(
    paths: &SidecarPaths,
    on_status: &dyn Fn(&str),
) -> (SidecarManager, Result<(), String>) {
    let mut manager = SidecarManager::new();

    if paths.packaged {
        println!(
            "[packaged] Embedded Postgres on port {}",
            POSTGRES_PORT_EMBEDDED
        );
        let mut pg = PostgresSidecar::new(
            paths.user_data_dir.clone(),
            paths.resources_dir.clone(),
            POSTGRES_PORT_EMBEDDED,
        );
        if let Err(err) = pg.start(on_status) {
            return (manager, Err(err));
        }
        manager.postgres = Some(pg);
    } else {
        println!("[dev] Using Docker for Postgres and PostgREST (make docker-run)");
    }

    if health_already_ok("postgrest") {
        println!("[postgrest] already healthy — not spawning");
    } else if let Err(err) = start_postgrest(&mut manager, paths) {
        return (manager, Err(err));
    }

    if health_already_ok("rust-api") {
        println!("[rust-api] already healthy — not spawning");
    } else if let Err(err) = start_rust_api(&mut manager, paths) {
        return (manager, Err(err));
    }

    if health_already_ok("nest-api") {
        println!("[nest-api] already healthy — not spawning");
    } else if let Err(err) = start_nest_api(&mut manager, paths) {
        return (manager, Err(err));
    }

    (manager, Ok(()))
}

/// Asserts the Angular electron build (`base href="./"`) is present (dev only).
pub fn assert_angular_electron_build(repo_root: &Path) -> Result<PathBuf, String> {
    let index = repo_root.join("frontend/dist/apps/www/browser/index.html");
    if !index.is_file() {
        return Err(format!(
            "Angular build not found: {}. Run: make tauri-build-frontend",
            index.display()
        ));
    }
    let html = fs::read_to_string(&index).map_err(|e| e.to_string())?;
    if !html.contains("base href=\"./\"") {
        return Err(
            "Angular build is not the Electron configuration (expected base href=\"./\").".into(),
        );
    }
    Ok(index)
}
