// Copyright (c) 2026 Interchouette-ITC
// SPDX-License-Identifier: BUSL-1.1

const { Menu } = require("electron");
const { MENU_ACTION_CHANNEL, MENU_DOM_EVENT } = require("./menu-channels");
const { checkForUpdates } = require("./auto-updater");

/**
 * @param {import('electron').BrowserWindow | null | undefined} targetWindow
 * @param {import('./menu-channels').MenuActionId} action
 */
function sendMenuAction(targetWindow, action) {
  if (!targetWindow || targetWindow.isDestroyed()) {
    return;
  }
  const webContents = targetWindow.webContents;
  const deliver = () => {
    webContents.send(MENU_ACTION_CHANNEL, { action });
    const script = `window.dispatchEvent(new CustomEvent(${JSON.stringify(MENU_DOM_EVENT)},{detail:{action:${JSON.stringify(action)}}}));`;
    webContents.executeJavaScript(script).catch(() => {});
  };
  if (webContents.isLoading()) {
    webContents.once("did-finish-load", deliver);
    return;
  }
  deliver();
}

/**
 * @param {{
 *   app: import('electron').App;
 *   BrowserWindow: typeof import('electron').BrowserWindow;
 *   isDev: boolean;
 *   openAiChatWindow: () => void;
 *   resolveMenuTargetWindow: () => import('electron').BrowserWindow | null;
 *   getMainWindow: () => import('electron').BrowserWindow | null;
 *   getAiChatWindow: () => import('electron').BrowserWindow | null;
 *   reloadFocusedAppWindow: (ignoreCache: boolean) => void;
 * }} deps
 */
function buildApplicationMenu(deps) {
  const {
    app,
    BrowserWindow,
    isDev,
    openAiChatWindow,
    resolveMenuTargetWindow,
    getMainWindow,
    getAiChatWindow,
    reloadFocusedAppWindow,
  } = deps;

  const sendAbout = () => sendMenuAction(resolveMenuTargetWindow(), "about");
  const sendLegal = () => sendMenuAction(resolveMenuTargetWindow(), "legal");
  const sendFeedback = () =>
    sendMenuAction(resolveMenuTargetWindow(), "feedback");
  const sendSupportDevelopment = () =>
    sendMenuAction(resolveMenuTargetWindow(), "supportDevelopment");

  /** @returns {'main' | 'aiChat'} */
  const getMenuContext = () => {
    const target = resolveMenuTargetWindow();
    const mainWindow = getMainWindow();
    const chatWindow = getAiChatWindow();
    if (target && chatWindow && target === chatWindow) {
      return "aiChat";
    }
    if (target && mainWindow && target === mainWindow) {
      return "main";
    }
    return "main";
  };

  const menuContext = getMenuContext();
  const isMainContext = menuContext === "main";

  /** @type {import('electron').MenuItemConstructorOptions[]} */
  const editMenu = {
    label: "Edit",
    submenu: [
      { role: "undo" },
      { role: "redo" },
      { type: "separator" },
      { role: "cut" },
      { role: "copy" },
      { role: "paste" },
      { role: "selectAll" },
    ],
  };

  /** @type {import('electron').MenuItemConstructorOptions[]} */
  const viewSubmenu = [
    { role: "resetZoom" },
    { role: "zoomIn" },
    { role: "zoomOut" },
    { type: "separator" },
    { role: "togglefullscreen" },
  ];

  if (isDev) {
    viewSubmenu.push(
      { type: "separator" },
      {
        label: "Reload",
        accelerator: "CmdOrCtrl+R",
        click: () => reloadFocusedAppWindow(false),
      },
      {
        label: "Force Reload",
        accelerator: "CmdOrCtrl+Shift+R",
        click: () => reloadFocusedAppWindow(true),
      },
      { role: "toggleDevTools" },
    );
  }

  /** @type {import('electron').MenuItemConstructorOptions} */
  const viewMenu = {
    label: "View",
    submenu: viewSubmenu,
  };

  /** @type {import('electron').MenuItemConstructorOptions} */
  const helpMenu = {
    label: "Help",
    submenu: [
      {
        label: "Risk Disclaimer and Privacy",
        click: () => sendLegal(),
      },
      {
        label: "Send Feedback",
        click: () => sendFeedback(),
      },
      {
        label: "Support Development",
        click: () => sendSupportDevelopment(),
      },
      {
        label: "Check for Updates",
        click: () => checkForUpdates({ userInitiated: true }),
      },
      {
        label: "About OpenTrading",
        click: () => sendAbout(),
      },
    ],
  };

  /** @type {import('electron').MenuItemConstructorOptions[]} */
  const template = [];

  if (process.platform === "darwin") {
    template.push({
      label: app.name,
      submenu: [
        {
          label: "About OpenTrading",
          click: () => sendAbout(),
        },
        {
          label: "Check for Updates",
          click: () => checkForUpdates({ userInitiated: true }),
        },
        { type: "separator" },
        { role: "services" },
        { type: "separator" },
        { role: "hide" },
        { role: "hideOthers" },
        { role: "unhide" },
        { type: "separator" },
        { role: "quit" },
      ],
    });
  }

  /** @type {import('electron').MenuItemConstructorOptions} */
  const fileMenu = {
    label: "File",
    submenu: [
      {
        label: "Open AI Chat",
        accelerator: "CmdOrCtrl+Shift+A",
        click: () => openAiChatWindow(),
      },
      { type: "separator" },
      {
        label: "Add Section",
        accelerator: "CmdOrCtrl+Shift+N",
        enabled: isMainContext,
        click: () => sendMenuAction(getMainWindow(), "addSection"),
      },
      {
        label: "Add Symbol",
        accelerator: "CmdOrCtrl+Shift+W",
        enabled: isMainContext,
        click: () => sendMenuAction(getMainWindow(), "addSymbol"),
      },
      {
        label: "Screenshots",
        accelerator: "CmdOrCtrl+Shift+P",
        click: () => sendMenuAction(resolveMenuTargetWindow(), "screenshot"),
      },
      { type: "separator" },
      {
        label: "LLM Settings",
        accelerator: "CmdOrCtrl+Shift+L",
        click: () => sendMenuAction(resolveMenuTargetWindow(), "llmSettings"),
      },
      {
        label: "Configure Precomputed Data",
        accelerator: "CmdOrCtrl+Shift+D",
        click: () =>
          sendMenuAction(resolveMenuTargetWindow(), "precomputeConfig"),
      },
      {
        label: "Alert Sounds",
        click: () => sendMenuAction(resolveMenuTargetWindow(), "alertSounds"),
      },
      ...(process.platform === "darwin"
        ? []
        : [{ type: "separator" }, { role: "quit" }]),
    ],
  };

  template.push(fileMenu, editMenu, viewMenu);

  if (process.platform === "darwin") {
    template.push({
      label: "Window",
      submenu: [
        { role: "minimize" },
        { role: "zoom" },
        { type: "separator" },
        { role: "front" },
        { type: "separator" },
        { role: "window" },
      ],
    });
  }

  template.push(helpMenu);

  const menu = Menu.buildFromTemplate(template);
  Menu.setApplicationMenu(menu);
}

module.exports = {
  buildApplicationMenu,
  sendMenuAction,
};
