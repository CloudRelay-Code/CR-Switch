// Drive the installed renderer and its normal Tauri commands in a disposable profile.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { execFileSync, spawn } from "node:child_process";
import {
  existsSync,
  linkSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";

const exe = resolve(process.argv[2]);
const oldExe = process.argv[3] && resolve(process.argv[3]);
const windows = process.platform === "win32";
const fixture = fileURLToPath(
  new URL("./test_db_compatibility_fixture.py", import.meta.url),
);
const root = mkdtempSync(join(tmpdir(), "crs-database-gui-"));
const hash = (path) =>
  createHash("sha256").update(readFileSync(path)).digest("hex");
const runFixture = (action, file) =>
  execFileSync(windows ? "python" : "python3", [fixture, action, file], {
    stdio: "inherit",
  });

async function until(check, message) {
  const deadline = Date.now() + 60_000;
  let lastError;
  do {
    try {
      const value = await check();
      if (value) return value;
    } catch (error) {
      lastError = error;
    }
    await delay(150);
  } while (Date.now() < deadline);
  throw new Error(message, { cause: lastError });
}

async function localPort() {
  const server = createServer();
  await new Promise((ok, fail) =>
    server.once("error", fail).listen(0, "127.0.0.1", ok),
  );
  const port = server.address().port;
  await new Promise((ok) => server.close(ok));
  return port;
}

function alive(pid) {
  if (!pid) return false;
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

async function withDesktop(home, program, inspect) {
  const port = await localPort();
  const url = "http://127.0.0.1:" + port;
  // Do not pass build credentials or client configuration overrides to the desktop.
  const launchVariables = [
    "PATH",
    "PATHEXT",
    "SYSTEMROOT",
    "WINDIR",
    "COMSPEC",
    "TEMP",
    "TMP",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "DISPLAY",
    "XAUTHORITY",
    "DBUS_SESSION_BUS_ADDRESS",
    "XDG_RUNTIME_DIR",
    "LANG",
    "LC_ALL",
    "LD_LIBRARY_PATH",
  ];
  const env = Object.fromEntries(
    Object.entries(process.env).filter(([key]) =>
      launchVariables.includes(key.toUpperCase()),
    ),
  );
  env.CC_SWITCH_TEST_HOME = home;
  let appPid, service, socket;
  try {
    let evaluate;
    if (windows) {
      env.WEBVIEW2_USER_DATA_FOLDER = join(home, "webview");
      env.WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS =
        "--remote-debugging-port=" + port;
      service = spawn(program, [], { env, stdio: "inherit" });
      appPid = service.pid;
      const page = await until(async () => {
        const pages = await (await fetch(url + "/json/list")).json();
        return pages.find(
          (p) =>
            p.type === "page" && /^https?:\/\/tauri\.localhost\b/.test(p.url),
        );
      }, "WebView2 did not open the packaged Tauri page");
      socket = new WebSocket(page.webSocketDebuggerUrl);
      await new Promise((ok, fail) => {
        socket.onopen = ok;
        socket.onerror = fail;
      });
      let callId = 0;
      evaluate = (expression) =>
        new Promise((ok, fail) => {
          const id = ++callId;
          const onMessage = (event) => {
            const reply = JSON.parse(event.data);
            if (reply.id !== id) return;
            cleanup();
            if (reply.error || reply.result.exceptionDetails)
              fail(
                new Error(
                  JSON.stringify(reply.error || reply.result.exceptionDetails),
                ),
              );
            else ok(reply.result.result.value);
          };
          const timeout = setTimeout(() => {
            cleanup();
            fail(new Error("WebView2 evaluation timed out"));
          }, 12_000);
          function cleanup() {
            clearTimeout(timeout);
            socket.removeEventListener("message", onMessage);
          }
          socket.addEventListener("message", onMessage);
          socket.send(
            JSON.stringify({
              id,
              method: "Runtime.evaluate",
              params: { expression, awaitPromise: true, returnByValue: true },
            }),
          );
        });
    } else {
      // WebKitWebDriver starts this wrapper and reuses its PID for the candidate.
      const launcher = join(home, "launch-candidate");
      const pidFile = join(home, "desktop.pid");
      writeFileSync(
        launcher,
        '#!/bin/sh\nprintf "%s\\n" "$$" > "$CRS_TEST_PID_FILE"\nexec "$CRS_TEST_EXECUTABLE" "$@"\n',
        { mode: 0o700 },
      );
      Object.assign(env, {
        HOME: home,
        XDG_DATA_HOME: join(home, "data"),
        XDG_CONFIG_HOME: join(home, "config"),
        XDG_CACHE_HOME: join(home, "cache"),
        XDG_STATE_HOME: join(home, "state"),
        TAURI_WEBVIEW_AUTOMATION: "true",
        CRS_TEST_PID_FILE: pidFile,
        CRS_TEST_EXECUTABLE: program,
        GDK_BACKEND: "x11",
        LIBGL_ALWAYS_SOFTWARE: "1",
        WEBKIT_DISABLE_DMABUF_RENDERER: "1",
      });
      service = spawn("WebKitWebDriver", ["--host=local", "--port=" + port], {
        env,
        stdio: "inherit",
      });
      const command = async (path, body) => {
        const response = await fetch(url + path, {
          method: body ? "POST" : "GET",
          headers: { "Content-Type": "application/json" },
          body: body && JSON.stringify(body),
          signal: AbortSignal.timeout(65_000),
        });
        const { value } = await response.json();
        if (!response.ok || value?.error)
          throw new Error(value?.message || "WebKitWebDriver failed");
        return value;
      };
      await until(
        async () => (await command("/status")).ready,
        "WebKitWebDriver did not start",
      );
      const { sessionId } = await command("/session", {
        capabilities: {
          alwaysMatch: { "webkitgtk:browserOptions": { binary: launcher } },
        },
      });
      appPid = Number(readFileSync(pidFile, "utf8").trim());
      evaluate = async (expression) => {
        const value = await command(
          "/session/" + sessionId + "/execute/async",
          {
            script:
              "const done = arguments[arguments.length-1]; Promise.resolve(" +
              expression +
              ").then(v => done({value:v}), e => done({failure:String(e)}));",
            args: [],
          },
        );
        if (value.failure) throw new Error(value.failure);
        return value.value;
      };
    }
    await until(
      () =>
        evaluate(
          "Boolean(document.querySelector('#root')?.innerText && window.__TAURI_INTERNALS__)",
        ),
      "Desktop renderer did not show content",
    );
    await inspect(evaluate);
    await evaluate(
      "(setTimeout(() => window.__TAURI_INTERNALS__.invoke('plugin:process|exit', {code:0}), 50), true)",
    );
    await until(
      () => !alive(appPid),
      "Desktop did not finish normal exit cleanup",
    );
  } finally {
    socket?.close();
    if (alive(appPid)) process.kill(appPid);
    service?.kill();
  }
}

const issue = "window.__TAURI_INTERNALS__.invoke('get_init_error')";

function sharedClientFiles(home) {
  const claude = join(home, ".claude", "settings.json");
  const codex = join(home, ".codex", "config.toml");
  const auth = join(home, ".codex", "auth.json");
  mkdirSync(dirname(claude), { recursive: true });
  mkdirSync(dirname(codex), { recursive: true });
  const route = {
    ANTHROPIC_BASE_URL: "http://127.0.0.1:15721",
    ANTHROPIC_AUTH_TOKEN: "cc-fixture-only",
  };
  const key = { OPENAI_API_KEY: "cc-codex-fixture-only" };
  writeFileSync(claude, JSON.stringify({ env: route }));
  writeFileSync(auth, JSON.stringify(key));
  // An existing compression preference lets the restore check compare every byte
  // without mixing in Codex's normal first-start initialization.
  writeFileSync(
    codex,
    'model_provider = "cc_fixture"\n[model_providers.cc_fixture]\nname = "CC fixture"\nbase_url = "http://127.0.0.1:15721/v1"\nwire_api = "responses"\n\n[features]\nlocal_thread_store_compression = false\n',
  );
  return () => {
    const current = JSON.parse(readFileSync(claude, "utf8")).env;
    for (const [name, value] of Object.entries(route))
      assert.equal(current[name], value);
    assert.equal(
      JSON.parse(readFileSync(auth, "utf8")).OPENAI_API_KEY,
      key.OPENAI_API_KEY,
    );
    const config = readFileSync(codex, "utf8");
    assert.match(config, /^model_provider\s*=\s*"cc_fixture"$/m);
    assert.match(config, /^base_url\s*=\s*"http:\/\/127\.0\.0\.1:15721\/v1"$/m);
  };
}
async function checkKnown(evaluate) {
  assert.equal(await evaluate(issue), null);
  assert.equal(
    await evaluate(
      "window.__TAURI_INTERNALS__.invoke('get_providers',{app:'claude'}).then(p => p['gui-synthetic']?.name)",
    ),
    "GUI Synthetic",
  );
  for (const app of ["claude", "codex"]) {
    assert.equal(
      await evaluate(
        "window.__TAURI_INTERNALS__.invoke('get_app_mode',{appType:'" +
          app +
          "'}).then(m => m.takeoverDeferred)",
      ),
      true,
    );
  }
}

try {
  for (const kind of ["first-import", "existing"]) {
    const home = join(root, kind);
    const cc = join(home, ".cc-switch", "cc-switch.db");
    const cr = join(home, ".cr-switch", "cc-switch.db");
    runFixture(kind === "existing" ? "seed-coexist" : "seed", cc);
    if (kind === "existing") runFixture("seed", cr);
    const before = hash(cc);
    const verifyClients = sharedClientFiles(home);
    for (let launch = 1; launch <= 2; launch++) {
      await withDesktop(home, exe, checkKnown);
      verifyClients();
      runFixture("verify", cr);
      const dir = join(dirname(cr), "schema-compat", "snapshots");
      const snapshots = readdirSync(dir).filter((v) => v.endsWith(".db"));
      assert.equal(snapshots.length, 1);
      runFixture("verify", join(dir, snapshots[0]));
      assert.equal(hash(cc), before);
      console.log(
        kind +
          " launch " +
          launch +
          " preserved source, snapshot, v30 data and both routes",
      );
    }
  }
  for (const origin of [".cr-switch", ".cc-switch"]) {
    const home = join(root, "unknown-" + origin);
    const path = join(home, origin, "cc-switch.db");
    runFixture("seed-unknown", path);
    const before = hash(path);
    const verifyClients = sharedClientFiles(home);
    const chosenPort = await localPort();
    for (let launch = 1; launch <= 2; launch++) {
      await withDesktop(home, exe, async (evaluate) => {
        const invoke = (command, args = {}) =>
          evaluate(
            `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)},${JSON.stringify(args)})`,
          );
        const warning = await evaluate(issue);
        assert.equal(warning.kind, "database_warning");
        assert.equal(warning.reason, "unsupported_schema");
        assert.equal(warning.db_version, 30);
        assert.equal(warning.path, path);
        await until(
          () =>
            evaluate(
              `Array.from(document.querySelectorAll('#content-area button')).some(button => button.title === ${JSON.stringify(path)})`,
            ),
          "The warning and original folder action did not appear in the main app",
        );
        const config = await invoke("get_global_proxy_config");
        if (launch === 1) {
          config.listenPort = chosenPort;
          await invoke("update_global_proxy_config", { config });
        } else {
          assert.equal(config.listenPort, chosenPort);
        }
        assert.ok(await invoke("get_providers", { app: "claude" }));
      });
      assert.equal(hash(path), before);
      verifyClients();
    }
    if (origin === ".cc-switch")
      assert.equal(existsSync(join(home, ".cr-switch", "cc-switch.db")), false);
    console.log(
      origin +
        " unknown format showed a warning, preserved the source and saved edits across launches",
    );
  }
  const restoreHome = join(root, "running-restore");
  const sourceDb = join(restoreHome, ".cc-switch", "cc-switch.db");
  const targetDb = join(restoreHome, ".cr-switch", "cc-switch.db");
  runFixture("seed-coexist", sourceDb);
  runFixture("seed-claimed-route", targetDb);
  sharedClientFiles(restoreHome);
  const codexConfig = join(restoreHome, ".codex", "config.toml");
  const codexAuth = join(restoreHome, ".codex", "auth.json");
  const foreign = [sourceDb, codexConfig, codexAuth];
  const originals = foreign.map(hash);
  const claudePath = join(restoreHome, ".claude", "settings.json");
  await withDesktop(restoreHome, exe, async (evaluate) => {
    const invoke = (command, args = {}) =>
      evaluate(
        `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)},${JSON.stringify(args)})`,
      );
    await checkKnown(evaluate);
    const filename = await invoke("create_db_backup");
    const config = await invoke("get_global_proxy_config");
    config.listenPort = await localPort();
    await invoke("update_global_proxy_config", { config });
    await invoke("set_proxy_takeover_for_app", {
      appType: "claude",
      enabled: true,
      stack: false,
      route: "gui-synthetic",
    });
    const { running, port } = await invoke("get_proxy_status");
    assert.ok(running);
    const origin = "http://127.0.0.1:" + port;
    const claimed = JSON.parse(readFileSync(claudePath, "utf8"));
    assert.equal(claimed.env.ANTHROPIC_BASE_URL, origin);
    const health = await fetch(origin + "/health", {
      signal: AbortSignal.timeout(3_000),
    });
    assert.ok(health.ok);
    await health.text();
    claimed.hooks = { Stop: [] };
    writeFileSync(claudePath, JSON.stringify(claimed));
    await invoke("restore_db_backup", { filename });
    assert.equal((await invoke("get_proxy_status")).running, false);
    const restored = JSON.parse(readFileSync(claudePath, "utf8"));
    assert.equal(
      restored.env.ANTHROPIC_BASE_URL,
      "https://probe.example.invalid",
    );
    assert.equal(restored.env.ANTHROPIC_AUTH_TOKEN, "fixture-only");
    assert.deepEqual(restored.hooks, claimed.hooks);
    assert.equal(
      (await invoke("get_app_mode", { appType: "codex" })).takeoverDeferred,
      true,
    );
    assert.deepEqual(foreign.map(hash), originals);
  });
  assert.deepEqual(foreign.map(hash), originals);
  runFixture("verify", targetDb);
  console.log(
    "Live backup restore returned Claude to direct mode and preserved the unclaimed Codex route",
  );
  const lockedHome = join(root, "locked");
  const locked = join(lockedHome, ".cr-switch", "cc-switch.db");
  runFixture("seed", locked);
  runFixture("seed-coexist", join(lockedHome, ".cc-switch", "cc-switch.db"));
  const lock = spawn(
    windows ? "python" : "python3",
    [fixture, "hold-exclusive", locked],
    { stdio: ["pipe", "pipe", "inherit"] },
  );
  try {
    let signal = "";
    lock.stdout.on("data", (data) => {
      signal += data;
    });
    await until(() => signal.includes("locked"), "Unable to lock the fixture");
    const before = hash(locked);
    await withDesktop(lockedHome, exe, async (evaluate) => {
      assert.equal((await evaluate(issue)).reason, "database_busy");
      assert.ok((await evaluate("document.body.innerText")).includes(locked));
    });
    assert.equal(hash(locked), before);
  } finally {
    lock.stdin.end("q");
    await until(() => lock.exitCode !== null, "Fixture lock did not release");
  }
  await withDesktop(lockedHome, exe, checkKnown);
  runFixture("verify", locked);
  console.log(
    "The locked database stayed intact and opened after the lock was released",
  );
  const home = join(root, "v29");
  const cr = join(home, ".cr-switch", "cc-switch.db");
  runFixture("seed-v29", cr);
  await withDesktop(home, exe, async (evaluate) =>
    assert.equal(await evaluate(issue), null),
  );
  runFixture("verify-v29", cr);
  if (oldExe) {
    const rollback = join(root, "old-client");
    const cc = join(rollback, ".cc-switch", "cc-switch.db");
    mkdirSync(dirname(cc), { recursive: true });
    linkSync(cr, cc);
    await withDesktop(rollback, oldExe, async (evaluate) =>
      assert.equal(await evaluate(issue), null),
    );
    runFixture("verify-v29", cc);
    console.log("The prior client opened the same v29 database");
  }
  // WebView2 can keep files open briefly after the desktop process exits.
  rmSync(root, {
    recursive: true,
    force: true,
    maxRetries: 10,
    retryDelay: 200,
  });
} catch (error) {
  console.error("Startup fixture retained at " + root);
  throw error;
}
