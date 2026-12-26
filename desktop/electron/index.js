// Copyright (c) 2026 Interchouette-ITC
// SPDX-License-Identifier: BUSL-1.1

const { app, BrowserWindow, nativeImage, ipcMain } = require("electron");
const url = require("url");
const path = require("path");
const http = require("http");
const { spawn } = require("child_process");
const fs = require("fs");
const { PostgresSidecar } = require("./postgres-sidecar");
const { buildApplicationMenu } = require("./application-menu");
const { scheduleStartupCheck } = require("./auto-updater");
const {
  loadBackendEnv,
  configuredFeedbackEnvKeys,
  configuredLlmEnvKeys,
  pickFeedbackEnvVars,
  pickLlmEnvVars,
  pickSidecarEnvVars,
} = require("./env-config");

app.setName("OpenTrading");

const NEST_PORT = 3000;
const RUST_PORT = 2000;
const PGRST_PORT = 2345;
const POSTGRES_PORT_DOCKER = 5433;
const POSTGRES_PORT_EMBEDDED = 15433;

function postgresPort() {
  return app.isPackaged ? POSTGRES_PORT_EMBEDDED : POSTGRES_PORT_DOCKER;
}

const SIDECAR_PROBE_INTERVAL_MS = 250;
const SIDECAR_READY_TIMEOUT_MS = 60_000;
const SIDECAR_PROBE_REQUEST_MS = 2_000;
const SPLASH_MIN_DISPLAY_MS = 1_500;
const APP_READY_CHANNEL = "app-ready";
const APP_READY_TIMEOUT_MS = 30_000;

const SIDECAR_HEALTH_CHECKS = [
  {
    label: "nest-api",
    url: `http://127.0.0.1:${NEST_PORT}/api/health`,
  },
  {
    label: "rust-api",
    url: `http://127.0.0.1:${RUST_PORT}/health`,
  },
  {
    label: "postgrest",
    url: `http://127.0.0.1:${PGRST_PORT}/`,
  },
];

const PGRST_JWT_SECRET =
  "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const PGRST_DB_PASSWORD = "dev-secret-postgrest";
const SESSION_SECRET = process.env.SESSION_SECRET || "dev-secret-change-me";

/** @type {import('child_process').ChildProcess[]} */
const sidecars = [];

/** @type {PostgresSidecar | null} */
let postgresSidecar = null;

/** @type {import('electron').BrowserWindow | null} */
let splash = null;

/** @type {import('electron').BrowserWindow | null} */
let win = null;

/** @type {import('electron').BrowserWindow | null} */
let aiChatWindow = null;

/** @type {import('electron').BrowserWindow | null} */
let lastMenuTargetWindow = null;

let splashDomReady = false;

/** @param {import('electron').BrowserWindow} browserWindow */
function trackMenuTargetWindow(browserWindow) {
  browserWindow.on("focus", () => {
    lastMenuTargetWindow = browserWindow;
    refreshApplicationMenu();
  });
}

function isAppContentWindow(browserWindow) {
  if (!browserWindow || browserWindow.isDestroyed()) {
    return false;
  }
  if (browserWindow === splash) {
    return false;
  }
  return browserWindow === win || browserWindow === aiChatWindow;
}

function resolveMenuTargetWindow() {
  const focused = BrowserWindow.getFocusedWindow();
  if (isAppContentWindow(focused)) {
    return focused;
  }
  if (isAppContentWindow(lastMenuTargetWindow)) {
    return lastMenuTargetWindow;
  }
  if (win && !win.isDestroyed()) {
    return win;
  }
  if (aiChatWindow && !aiChatWindow.isDestroyed()) {
    return aiChatWindow;
  }
  return null;
}

function getMainWindow() {
  return win;
}

function getAiChatWindow() {
  return aiChatWindow;
}

function refreshApplicationMenu() {
  buildApplicationMenu({
    app,
    BrowserWindow,
    isDev: !app.isPackaged,
    openAiChatWindow,
    resolveMenuTargetWindow,
    getMainWindow,
    getAiChatWindow,
    reloadFocusedAppWindow,
  });
}

function repoRoot() {
  return path.resolve(__dirname, "../..");
}

function appIconPath() {
  return path.join(__dirname, "icon.png");
}

function angularIndexPath() {
  return path.join(
    __dirname,
    "../../frontend/dist/apps/www/browser/index.html",
  );
}

function preloadPath() {
  return path.join(__dirname, "preload.js");
}

function browserWebPreferences() {
  return {
    preload: preloadPath(),
    contextIsolation: true,
    nodeIntegration: false,
    webSecurity: false,
  };
}

/** @param {string | undefined} hashRoute Route without leading # (e.g. ai-chat). */
function angularIndexUrl(hashRoute) {
  const base = url.format({
    pathname: angularIndexPath(),
    protocol: "file:",
    slashes: true,
  });
  if (!hashRoute) {
    return base;
  }
  const normalized = hashRoute.replace(/^\//, "");
  return `${base}#/${normalized}`;
}

/**
 * @param {string} rawUrl
 * @returns {string | undefined}
 */
function hashRouteFromUrl(rawUrl) {
  const hashIndex = rawUrl.indexOf("#");
  if (hashIndex < 0) {
    return undefined;
  }
  const hash = rawUrl.slice(hashIndex + 1).replace(/^\/?/, "");
  return hash || undefined;
}

/**
 * @param {import('electron').BrowserWindow} browserWindow
 * @param {boolean} ignoreCache
 */
async function reloadAppWindow(browserWindow, ignoreCache) {
  if (!browserWindow || browserWindow.isDestroyed()) {
    return;
  }
  const hashRoute = hashRouteFromUrl(browserWindow.webContents.getURL());
  const target = angularIndexUrl(hashRoute);
  if (ignoreCache) {
    await browserWindow.webContents.session.clearCache();
  }
  await browserWindow.loadURL(target);
}

/**
 * @param {boolean} ignoreCache
 */
function reloadFocusedAppWindow(ignoreCache) {
  const target = resolveMenuTargetWindow();
  if (!target) {
    return;
  }
  reloadAppWindow(target, ignoreCache).catch((err) => {
    console.error("[reload]", err instanceof Error ? err.message : err);
  });
}

/** @param {import('electron').BrowserWindow} childWindow */
function registerAiChatWindow(childWindow) {
  aiChatWindow = childWindow;
  trackMenuTargetWindow(childWindow);
  childWindow.on("closed", () => {
    if (aiChatWindow === childWindow) {
      aiChatWindow = null;
    }
  });
}

function showAiChatWindowMaximized(childWindow) {
  if (!childWindow || childWindow.isDestroyed()) {
    return;
  }
  if (childWindow.isMinimized()) {
    childWindow.restore();
  }
  childWindow.maximize();
  childWindow.show();
  childWindow.focus();
}

function openAiChatWindow() {
  if (aiChatWindow && !aiChatWindow.isDestroyed()) {
    showAiChatWindowMaximized(aiChatWindow);
    return;
  }
  const child = new BrowserWindow({
    width: 1280,
    height: 800,
    show: false,
    icon: nativeImage.createFromPath(appIconPath()),
    webPreferences: browserWebPreferences(),
  });
  registerAiChatWindow(child);
  child.loadURL(angularIndexUrl("ai-chat"));
  child.once("ready-to-show", () => {
    showAiChatWindowMaximized(child);
  });
}

function assertElectronBuild(indexPath) {
  const html = fs.readFileSync(indexPath, "utf8");
  if (!html.includes('base href="./"')) {
    console.error(
      'Angular build is not the Electron configuration (expected base href="./").',
    );
    console.error("Run: make desktop-build-frontend");
    app.quit();
    process.exit(1);
  }
}

function sidecarBinary(name) {
  const fileName = process.platform === "win32" ? `${name}.exe` : name;
  if (app.isPackaged) {
    return path.join(process.resourcesPath, "binaries", fileName);
  }
  const staged = path.join(__dirname, "binaries", fileName);
  if (fs.existsSync(staged)) {
    return staged;
  }
  return null;
}

function rustApiBinary() {
  const packaged = sidecarBinary("open-trading-api");
  if (packaged) {
    return packaged;
  }
  const staged = path.join(__dirname, "binaries/open-trading-api");
  if (fs.existsSync(staged)) {
    return staged;
  }
  const debug = path.join(repoRoot(), "backend/target/debug/open-trading-api");
  if (fs.existsSync(debug)) {
    return debug;
  }
  return path.join(repoRoot(), "backend/target/release/open-trading-api");
}

function mcpBinary() {
  const packaged = sidecarBinary("open-trading-mcp");
  if (packaged) {
    return packaged;
  }
  const fileName =
    process.platform === "win32" ? "open-trading-mcp.exe" : "open-trading-mcp";
  const staged = path.join(__dirname, "binaries", fileName);
  if (fs.existsSync(staged)) {
    return staged;
  }
  const debug = path.join(repoRoot(), "backend/target/debug", fileName);
  if (fs.existsSync(debug)) {
    return debug;
  }
  return path.join(repoRoot(), "backend/target/release", fileName);
}

/** @param {Record<string, string>} backendEnv */
function mcpEnabledFromEnv(backendEnv) {
  const raw = backendEnv.MCP_ENABLED;
  if (raw === undefined || raw.trim() === "") {
    return true;
  }
  const normalized = raw.trim();
  return normalized !== "0" && !/^false$/i.test(normalized);
}

function postgrestBinary() {
  return sidecarBinary("postgrest");
}

function nestApiDir() {
  if (app.isPackaged) {
    return path.join(process.resourcesPath, "nest-api");
  }
  return path.join(repoRoot(), "frontend/dist/apps/api");
}

function spawnSidecar(label, command, args, options) {
  const proc = spawn(command, args, {
    ...options,
    stdio: ["ignore", "pipe", "pipe"],
  });
  proc.on("error", (err) => {
    console.error(`[${label}] spawn failed:`, err.message);
  });
  proc.stdout?.on("data", (chunk) => {
    process.stdout.write(`[${label}] ${chunk}`);
  });
  proc.stderr?.on("data", (chunk) => {
    process.stderr.write(`[${label}] ${chunk}`);
  });
  proc.on("exit", (code, signal) => {
    console.log(`[${label}] exited code=${code} signal=${signal ?? ""}`);
  });
  sidecars.push(proc);
  return proc;
}

function startPostgrest() {
  const bin = postgrestBinary();
  if (!bin || !fs.existsSync(bin)) {
    if (app.isPackaged) {
      console.error("[postgrest] Binary not found in app bundle");
      return null;
    }
    console.log(
      "[postgrest] Using external PostgREST on port",
      PGRST_PORT,
      "(make docker-run-rest)",
    );
    return null;
  }
  const dbUri = `postgres://authenticator:${PGRST_DB_PASSWORD}@127.0.0.1:${postgresPort()}/open_trading`;
  return spawnSidecar("postgrest", bin, [], {
    env: {
      ...process.env,
      PGRST_DB_URI: dbUri,
      PGRST_DB_SCHEMA: "public",
      PGRST_DB_ANON_ROLE: "web_user",
      PGRST_JWT_SECRET,
      PGRST_SERVER_PORT: String(PGRST_PORT),
    },
  });
}

function backendDir() {
  return path.join(repoRoot(), "backend");
}

function rustApiWorkingDirectory() {
  const dir = backendDir();
  return fs.existsSync(dir) ? dir : undefined;
}

/** Merges LLM keys from backend/.env; Electron overrides win for DB/session/bind. */
function buildRustApiEnv(postgresPortValue) {
  const { vars: backendEnv, path: envPath } = loadBackendEnv({
    repoRoot,
    isPackaged: app.isPackaged,
    resourcesPath: app.isPackaged ? process.resourcesPath : undefined,
  });
  const llmEnv = pickLlmEnvVars(backendEnv);
  const sidecarEnv = pickSidecarEnvVars(backendEnv);
  const feedbackEnv = pickFeedbackEnvVars(backendEnv);
  const mcpBin = mcpBinary();
  const mcpEnabled = mcpEnabledFromEnv(backendEnv);
  const mcpBinExists = fs.existsSync(mcpBin);
  if (envPath) {
    const llmKeys = configuredLlmEnvKeys(backendEnv);
    const demo = llmEnv.LLM_DEMO_KEYS_ENABLED ?? "(unset)";
    const groq = llmEnv.GROQ_API_KEY?.trim();
    const zai = llmEnv.ZAI_API_KEY?.trim();
    console.log(
      `[rust-api] Loaded ${llmKeys.length} LLM vars from ${envPath}` +
        (llmKeys.length > 0 ? ` (${llmKeys.join(", ")})` : ""),
    );
    console.log(
      `[rust-api] LLM_DEMO_KEYS_ENABLED=${demo}, GROQ_API_KEY=${groq ? "(set)" : "(unset)"}, ZAI_API_KEY=${zai ? "(set)" : "(unset)"}`,
    );
    const feedbackKeys = configuredFeedbackEnvKeys(backendEnv);
    const feedbackReady = feedbackKeys.length === 2;
    console.log(
      `[rust-api] Slack feedback ${feedbackReady ? "configured" : "not configured"}` +
        (feedbackKeys.length > 0 ? ` (${feedbackKeys.join(", ")} set)` : ""),
    );
  } else {
    console.log(
      "[rust-api] No backend .env found; LLM demo keys must be in shell env or LLM Settings",
    );
  }
  console.log(
    `[rust-api] MCP_ENABLED=${mcpEnabled}, MCP_BIN=${mcpBin} (${mcpBinExists ? "exists" : "missing"})`,
  );
  if (mcpEnabled && !mcpBinExists) {
    console.error(
      `[rust-api] MCP_ENABLED=true but MCP binary not found at ${mcpBin}. ` +
        "Run: cd backend && cargo build --bin open-trading-mcp",
    );
  }
  return {
    ...process.env,
    ...llmEnv,
    ...sidecarEnv,
    ...feedbackEnv,
    SESSION_SECRET,
    POSTGRES_HOST: "127.0.0.1",
    POSTGRES_PORT: String(postgresPortValue),
    POSTGRES_NAME: "open_trading",
    POSTGRES_USER_API: "rust_api",
    POSTGRES_PASSWORD_API: "dev-secret-rust-api",
    ADDR: "127.0.0.1",
    PORT: String(RUST_PORT),
    MCP_ENABLED: mcpEnabled ? "true" : "false",
    ...(mcpEnabled ? { MCP_BIN: mcpBin } : {}),
  };
}

function startRustApi() {
  const bin = rustApiBinary();
  if (!fs.existsSync(bin)) {
    console.error(`Rust API binary not found: ${bin}`);
    console.error("Run: make desktop-dev");
    return null;
  }
  console.log(`[rust-api] Spawning ${bin}`);
  return spawnSidecar("rust-api", bin, [], {
    cwd: rustApiWorkingDirectory(),
    env: buildRustApiEnv(postgresPort()),
  });
}

function startNestApi() {
  const cwd = nestApiDir();
  const mainJs = path.join(cwd, "main.js");
  if (!fs.existsSync(mainJs)) {
    console.error(`Nest API build not found: ${mainJs}`);
    console.error("Run: make desktop-build-frontend");
    return null;
  }
  return spawnSidecar("nest-api", process.execPath, [mainJs], {
    cwd,
    env: {
      ...process.env,
      ELECTRON_RUN_AS_NODE: "1",
      SESSION_SECRET,
      COOKIE_SECURE: "false",
      COOKIE_SAME_SITE: "false",
      PORT: String(NEST_PORT),
      RUST_BACKEND_URL: `http://127.0.0.1:${RUST_PORT}`,
      PGRST_URL: `http://127.0.0.1:${PGRST_PORT}`,
      NODE_ENV: "production",
    },
  });
}

function splashHtmlPath() {
  return path.join(__dirname, "splash.html");
}

function showSplash() {
  splashDomReady = false;
  splash = new BrowserWindow({
    width: 420,
    height: 160,
    frame: false,
    resizable: false,
    center: true,
    show: false,
    alwaysOnTop: true,
    skipTaskbar: true,
    backgroundColor: "#0f172a",
    icon: nativeImage.createFromPath(appIconPath()),
    webPreferences: {
      nodeIntegration: false,
      contextIsolation: true,
    },
  });
  splash.webContents.once("did-finish-load", () => {
    splashDomReady = true;
  });
  splash.once("ready-to-show", () => {
    splash?.show();
    splash?.focus();
  });
  splash.loadFile(splashHtmlPath());
}

function showMainWindow() {
  if (!win || win.isDestroyed()) {
    return;
  }
  win.show();
  win.maximize();
  win.focus();
}

function setSplashStatus(message) {
  if (!splash || splash.isDestroyed()) {
    return;
  }
  const apply = () => {
    splash?.webContents
      .executeJavaScript(
        `(function(){var el=document.getElementById("splash-status");if(el)el.textContent=${JSON.stringify(message)};})();`,
      )
      .catch(() => {});
  };
  if (splashDomReady) {
    apply();
  } else {
    splash.webContents.once("did-finish-load", apply);
  }
}

function closeSplash() {
  if (splash && !splash.isDestroyed()) {
    splash.close();
  }
  splash = null;
}

function configureChildWindows(parent) {
  parent.webContents.setWindowOpenHandler(({ frameName }) => {
    if (frameName !== "ai-chat-window") {
      return { action: "allow" };
    }
    return {
      action: "allow",
      overrideBrowserWindowOptions: {
        show: false,
        icon: nativeImage.createFromPath(appIconPath()),
        webPreferences: browserWebPreferences(),
      },
    };
  });

  parent.webContents.on("did-create-window", (childWindow, { frameName }) => {
    if (frameName !== "ai-chat-window") {
      return;
    }
    registerAiChatWindow(childWindow);
    const reveal = () => showAiChatWindowMaximized(childWindow);
    if (childWindow.isVisible()) {
      reveal();
      return;
    }
    childWindow.once("ready-to-show", reveal);
  });
}

function createWindow() {
  const indexPath = angularIndexPath();
  if (!fs.existsSync(indexPath)) {
    console.error(`Angular build not found: ${indexPath}`);
    console.error("Run: make desktop-build-frontend");
    app.quit();
    return;
  }

  assertElectronBuild(indexPath);

  win = new BrowserWindow({
    width: 1280,
    height: 800,
    show: false,
    icon: nativeImage.createFromPath(appIconPath()),
    webPreferences: browserWebPreferences(),
  });

  trackMenuTargetWindow(win);
  lastMenuTargetWindow = win;

  win.loadURL(angularIndexUrl());

  configureChildWindows(win);
}

function killSidecars() {
  for (const proc of sidecars) {
    if (proc && !proc.killed) {
      proc.kill();
    }
  }
  postgresSidecar?.stop();
}

function probeHttp(probeUrl) {
  return new Promise((resolve) => {
    const req = http.get(
      probeUrl,
      { timeout: SIDECAR_PROBE_REQUEST_MS },
      (res) => {
        res.resume();
        resolve(res.statusCode >= 200 && res.statusCode < 400);
      },
    );
    req.on("error", () => resolve(false));
    req.on("timeout", () => {
      req.destroy();
      resolve(false);
    });
  });
}

async function isSidecarReady(check) {
  return probeHttp(check.url);
}

async function waitForSidecars() {
  const pending = new Set(SIDECAR_HEALTH_CHECKS.map((check) => check.label));
  const deadline = Date.now() + SIDECAR_READY_TIMEOUT_MS;
  let lastPendingLog = 0;

  while (pending.size > 0) {
    if (Date.now() >= deadline) {
      throw new Error(
        `Timed out waiting for sidecars: ${[...pending].join(", ")}`,
      );
    }

    for (const check of SIDECAR_HEALTH_CHECKS) {
      if (!pending.has(check.label)) {
        continue;
      }
      setSplashStatus(`Starting ${check.label}…`);
      if (await isSidecarReady(check)) {
        pending.delete(check.label);
        console.log(`[startup] ${check.label} is ready`);
      }
    }

    if (pending.size > 0) {
      const now = Date.now();
      if (now - lastPendingLog >= 5000) {
        console.log(`[startup] still waiting for: ${[...pending].join(", ")}`);
        lastPendingLog = now;
      }
      await delay(SIDECAR_PROBE_INTERVAL_MS);
    }
  }
}

function delay(ms) {
  return new Promise((resolve) => {
    setTimeout(resolve, ms);
  });
}

async function waitForSplashMinDisplay(splashShownAt) {
  const remaining = SPLASH_MIN_DISPLAY_MS - (Date.now() - splashShownAt);
  if (remaining > 0) {
    await delay(remaining);
  }
}

function waitForAppReady() {
  return new Promise((resolve) => {
    const timeout = setTimeout(() => {
      console.warn("[startup] app-ready timeout — showing window anyway");
      resolve();
    }, APP_READY_TIMEOUT_MS);

    ipcMain.once(APP_READY_CHANNEL, () => {
      clearTimeout(timeout);
      console.log("[startup] app ready");
      resolve();
    });
  });
}

app.on("ready", async () => {
  refreshApplicationMenu();

  const splashShownAt = Date.now();
  showSplash();

  try {
    setSplashStatus("Starting services…");
    if (app.isPackaged) {
      postgresSidecar = new PostgresSidecar({
        userDataPath: app.getPath("userData"),
        resourcesPath: process.resourcesPath,
        port: POSTGRES_PORT_EMBEDDED,
      });
      await postgresSidecar.start(setSplashStatus);
    } else {
      console.log(
        "[dev] Using Docker for Postgres and PostgREST (make docker-run)",
      );
    }

    startPostgrest();
    startRustApi();
    startNestApi();
    await Promise.all([
      waitForSidecars(),
      waitForSplashMinDisplay(splashShownAt),
    ]);
  } catch (err) {
    console.error("[startup]", err instanceof Error ? err.message : err);
    setSplashStatus("Some services failed to start — check logs");
    await waitForSplashMinDisplay(splashShownAt);
    await delay(3000);
  }
  createWindow();
  setSplashStatus("Loading app…");
  await waitForAppReady();
  closeSplash();
  showMainWindow();
  scheduleStartupCheck();
});

app.on("window-all-closed", () => {
  killSidecars();
  if (process.platform !== "darwin") {
    app.quit();
  }
});

app.on("before-quit", () => {
  killSidecars();
});
