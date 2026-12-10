// Copyright (c) 2026 Interchouette-ITC
// SPDX-License-Identifier: BUSL-1.1
import assert from "node:assert/strict";
import {
  mkdtempSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import test from "node:test";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");

function fixture(run) {
  const dir = mkdtempSync(join(tmpdir(), "open-trading-release-test-"));
  try {
    run(dir);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

function invoke(script, cwd, env, args = []) {
  return spawnSync("bash", [join(root, "make", "release", script), ...args], {
    cwd,
    env: { ...process.env, ...env },
    encoding: "utf8",
  });
}

test("collects expected Linux assets and rejects a missing package", () => {
  fixture((dir) => {
    const source = join(dir, "desktop/electron/release");
    const unpacked = join(source, "win-unpacked");
    mkdirSync(unpacked, { recursive: true });
    for (const name of [
      "OpenTrading-1.0.0.AppImage",
      "OpenTrading-1.0.0.deb",
      "OpenTrading-1.0.0.rpm",
      "latest-linux.yml",
    ]) {
      writeFileSync(join(source, name), "fixture");
    }
    // Noise that must not be collected (old broad *.exe / recursive find).
    writeFileSync(join(unpacked, "postgres.exe"), "junk");
    writeFileSync(join(unpacked, "OpenTrading.exe"), "junk");
    writeFileSync(join(source, "linuxdeploy-x86_64.AppImage"), "junk");
    const env = { DESKTOP_SHELL: "electron", PLATFORM: "linux-x64" };
    const success = invoke("collect-release-assets.sh", dir, env);
    assert.equal(success.status, 0, success.stderr);
    assert.deepEqual(readdirSync(join(dir, "release-assets")).sort(), [
      "OpenTrading-1.0.0.AppImage",
      "OpenTrading-1.0.0.deb",
      "OpenTrading-1.0.0.rpm",
      "latest-linux.yml",
    ]);
    rmSync(join(dir, "release-assets"), { recursive: true });
    rmSync(join(source, "OpenTrading-1.0.0.rpm"));
    const failure = invoke("collect-release-assets.sh", dir, env);
    assert.notEqual(failure.status, 0);
    assert.match(failure.stderr, /Missing.*rpm/);
  });
});

for (const channel of ["stable", "pre-release"]) {
  test(`${channel} image tags go to five registries`, () => {
    fixture((dir) => {
      const bin = join(dir, "bin");
      const log = join(dir, "docker.log");
      mkdirSync(bin);
      writeFileSync(
        join(bin, "docker"),
        '#!/bin/sh\nprintf "%s\\n" "$*" >> "$DOCKER_LOG"\n',
        { mode: 0o755 },
      );
      const result = invoke("publish-release-images.sh", dir, {
        PATH: `${bin}:${process.env.PATH}`,
        DOCKER_LOG: log,
        DOCKER_USERNAME: "example",
        VERSION: "1.2.3",
        CHANNEL: channel,
      });
      assert.equal(result.status, 0, result.stderr);
      const calls = readFileSync(log, "utf8").trim().split("\n");
      const pushes = calls.filter((line) => line.startsWith("push "));
      const expectedTag = channel === "stable" ? "1.2.3" : "pre-release";
      assert.equal(pushes.length, channel === "stable" ? 10 : 5);
      for (const image of [
        "example/open-trading",
        "ghcr.io/open-trading-ai/open-trading",
        "ghcr.io/opentradingai/open-trading",
        "ghcr.io/interchouette-itc/open-trading",
        "ghcr.io/groussac/open-trading",
      ]) {
        assert.ok(pushes.includes(`push ${image}:${expectedTag}`));
        assert.equal(
          pushes.includes(`push ${image}:latest`),
          channel === "stable",
        );
      }
      assert.equal(
        pushes.some((line) => line.includes("ghcr.io/interchouette/")),
        false,
      );
    });
  });
}

test("push-ghcr-ot-worker pushes worker and ITC org only", () => {
  fixture((dir) => {
    const bin = join(dir, "bin");
    const log = join(dir, "docker.log");
    mkdirSync(bin);
    writeFileSync(
      join(bin, "docker"),
      '#!/bin/sh\nprintf "%s\\n" "$*" >> "$DOCKER_LOG"\n',
      { mode: 0o755 },
    );
    const result = invoke(
      "publish-release-images.sh",
      dir,
      {
        PATH: `${bin}:${process.env.PATH}`,
        DOCKER_LOG: log,
        DOCKER_USERNAME: "example",
        VERSION: "1.2.3",
        CHANNEL: "pre-release",
      },
      ["push-ghcr-ot-worker"],
    );
    assert.equal(result.status, 0, result.stderr);
    const pushes = readFileSync(log, "utf8")
      .trim()
      .split("\n")
      .filter((line) => line.startsWith("push "));
    assert.deepEqual(pushes, [
      "push ghcr.io/opentradingai/open-trading:pre-release",
      "push ghcr.io/interchouette-itc/open-trading:pre-release",
    ]);
  });
});

test("push-ghcr-personal pushes groussac only", () => {
  fixture((dir) => {
    const bin = join(dir, "bin");
    const log = join(dir, "docker.log");
    mkdirSync(bin);
    writeFileSync(
      join(bin, "docker"),
      '#!/bin/sh\nprintf "%s\\n" "$*" >> "$DOCKER_LOG"\n',
      { mode: 0o755 },
    );
    const result = invoke(
      "publish-release-images.sh",
      dir,
      {
        PATH: `${bin}:${process.env.PATH}`,
        DOCKER_LOG: log,
        DOCKER_USERNAME: "example",
        VERSION: "1.2.3",
        CHANNEL: "pre-release",
      },
      ["push-ghcr-personal"],
    );
    assert.equal(result.status, 0, result.stderr);
    const pushes = readFileSync(log, "utf8")
      .trim()
      .split("\n")
      .filter((line) => line.startsWith("push "));
    assert.deepEqual(pushes, [
      "push ghcr.io/groussac/open-trading:pre-release",
    ]);
  });
});
