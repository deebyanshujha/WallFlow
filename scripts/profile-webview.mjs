import { spawn } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { setTimeout as wait } from "node:timers/promises";

const [variant, executable, image] = process.argv.slice(2);
if (!/^(baseline|v2(?:-[a-z]+)?)$/.test(variant ?? "") || !executable || !image || !process.env.LOCALAPPDATA) {
  throw new Error("Usage: node scripts/profile-webview.mjs baseline|v2 <isolated executable> <fixture JPEG>");
}
if (process.env.WALLFLOW_PROFILE_ISOLATED !== "1") {
  throw new Error("Run with an isolated profile build as described in docs/performance.md.");
}
const folder = join(process.env.LOCALAPPDATA, `com.wallflow.profile.${variant}`);
if (!readFileSync(executable).includes(Buffer.from(`com.wallflow.profile.${variant}`))) {
  throw new Error("The supplied executable does not contain the isolated profile identifier.");
}
const originals = join(folder, "wallpapers");
mkdirSync(originals, { recursive: true });
const port = 18309;
const endpoint = `http://127.0.0.1:${port}`;
const tileSelector = ":is(.wallpaper-tile, .tile)";
const sizes = (process.env.WALLFLOW_PROFILE_SIZES ?? "50,500,1000,5000").split(",").map(Number);
if (sizes.some(count => !Number.isInteger(count) || count < 1 || count > 5000)) {
  throw new Error("Fixture sizes must be between 1 and 5,000.");
}

function seed(count) {
  const original = resolve(image);
  const db = new DatabaseSync(join(folder, "wallflow.db"));
  db.exec(`CREATE TABLE IF NOT EXISTS wallpapers (
    id TEXT PRIMARY KEY, provider TEXT NOT NULL, remote_id TEXT NOT NULL, file_name TEXT NOT NULL,
    width INTEGER NOT NULL, height INTEGER NOT NULL, bytes INTEGER NOT NULL,
    downloaded_at INTEGER NOT NULL, category TEXT NOT NULL, author_name TEXT, author_url TEXT,
    source_url TEXT, is_favorite INTEGER NOT NULL DEFAULT 0, last_used_at INTEGER,
    UNIQUE (provider, remote_id)
  ); CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
  DELETE FROM wallpapers; BEGIN IMMEDIATE;`);
  const insert = db.prepare(`INSERT INTO wallpapers
    (id,provider,remote_id,file_name,width,height,bytes,downloaded_at,category,is_favorite)
    VALUES(?, 'fixture', ?, ?, 1280, 720, 65536, ?, 'landscape', 1)`);
  for (let index = 1; index <= count; index++) {
    const missing = variant === "v2-gallery" && index === count - 1;
    const portrait = variant === "v2-gallery" && index === count - 2 && process.env.WALLFLOW_PROFILE_PORTRAIT;
    const name = `fixture-${missing ? "missing-" : portrait ? "portrait-" : ""}${index}.jpg`;
    const path = join(originals, name);
    if (!missing && !existsSync(path)) copyFileSync(portrait || original, path);
    insert.run(`fixture:${index}`, String(index), name, index);
  }
  db.prepare("INSERT OR REPLACE INTO settings VALUES ('app', ?)").run(JSON.stringify({
    provider: "local", source_mode: "category", category: "nature", search_query: "",
    interval_hours: 24, preferred_hour: 9, keep_recent: 7, max_storage_mb: 500,
    start_with_windows: false, theme: "light", default_wallpaper_path: null,
    next_change_at: 2524608000, current_wallpaper_id: null, allow_nsfw: false,
  }));
  db.exec("COMMIT");
  db.close();
}

async function retry(check, timeout = 15_000) {
  const end = performance.now() + timeout;
  while (performance.now() < end) {
    try {
      const value = await check();
      if (value) return value;
    } catch { /* wait for WebView2 startup */ }
    await wait(100);
  }
  throw new Error("Timed out waiting for the isolated WebView2 fixture");
}

async function connect(url) {
  const socket = new WebSocket(url);
  await new Promise((resolve, reject) => {
    socket.addEventListener("open", resolve, { once: true });
    socket.addEventListener("error", reject, { once: true });
  });
  let sequence = 0;
  const events = [];
  return {
    events,
    close: () => socket.close(),
    send: (method, params = {}) => new Promise((resolve, reject) => {
      const id = ++sequence;
      const timeout = setTimeout(() => {
        socket.removeEventListener("message", receive);
        reject(new Error(`Timed out: ${method}`));
      }, 30_000);
      function receive({ data }) {
        const message = JSON.parse(data);
        if (message.id !== id) return;
        clearTimeout(timeout);
        socket.removeEventListener("message", receive);
        if (message.error) reject(new Error(message.error.message));
        else resolve(message.result);
      }
      socket.addEventListener("message", receive);
      socket.send(JSON.stringify({ id, method, params }));
    }),
    listen: () => socket.addEventListener("message", ({ data }) => {
      const message = JSON.parse(data);
      if (!message.id) events.push(message);
    }),
  };
}

function scrollSample(seconds, selector) {
  const scroller = document.querySelector("main");
  const intervals = [];
  let maximumCards = 0;
  let distance = 0;
  let lastDomCheck = -Infinity;
  const decodedWidths = new Set();
  return new Promise(resolve => requestAnimationFrame(start => {
    let previous = start;
    function frame(now) {
      const delta = now - previous;
      previous = now;
      intervals.push(delta);
      distance += delta * 1.6;
      const extent = scroller.scrollHeight - scroller.clientHeight;
      const position = distance % (2 * extent);
      scroller.scrollTop = position < extent ? position : 2 * extent - position;
      if (now - lastDomCheck > 200) {
        lastDomCheck = now;
        maximumCards = Math.max(maximumCards, document.querySelectorAll(selector).length);
        const image = document.querySelector(`${selector} img`);
        if (image?.complete && image.naturalWidth) decodedWidths.add(image.naturalWidth);
      }
      if (now - start < seconds * 1_000) {
        requestAnimationFrame(frame);
      } else {
        const elapsed = now - start;
        intervals.sort((a, b) => a - b);
        resolve({
          fps: +(intervals.length * 1_000 / elapsed).toFixed(1),
          p95FrameMs: +intervals[Math.floor(intervals.length * 0.95)].toFixed(1),
          maximumCards,
          extent,
          decodedWidths: [...decodedWidths],
        });
      }
    }
    requestAnimationFrame(frame);
  }));
}

function nativeWindow(pid, action) {
  const command = `
    Add-Type @'
      using System;
      using System.Runtime.InteropServices;
      public class ProfileWindow {
        [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr window, int mode);
        [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr window, IntPtr after,
          int x, int y, int width, int height, uint flags);
      }
'@
    $window = (Get-Process -Id ${pid}).MainWindowHandle
    if (!$window) { exit 1 }
    ${action}
  `;
  return new Promise((resolve, reject) => {
    const process = spawn("powershell.exe", ["-NoProfile", "-Command", command], { windowsHide: true, stdio: "ignore" });
    process.once("close", code => code === 0 ? resolve() : reject(new Error("Could not resize the test window")));
  });
}

async function galleryLayout(page, evaluate, count, pid) {
  const dimensions = [[780, 560], [900, 590], [1017, 630], [1279, 770], [1601, 850]];
  const sizes = [];
  async function verify() {
    await evaluate("new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))", true);
    const geometry = await evaluate(`(() => {
      const grid = document.querySelector(".wallpaper-grid");
      const scroller = document.querySelector("main");
      const rows = [...grid.querySelectorAll(".wallpaper-row")].map(row => ({
        rect: row.getBoundingClientRect(),
        cells: [...row.children].map(cell => cell.getBoundingClientRect()),
      }));
      const tolerance = 1 / devicePixelRatio + .05;
      const same = (a, b, limit = .05) => Math.abs(a - b) <= limit;
      const gridRect = grid.getBoundingClientRect();
      const contiguous = rows.every(({rect, cells}, i) =>
        (i === 0 || same(rows[i - 1].rect.bottom, rect.top)) &&
        cells.every((cell, j) => same(cell.top, rect.top) && same(cell.bottom, rect.bottom) &&
          same(cell.left, j ? cells[j - 1].right : rect.left) && same(cell.height, cell.width * 9 / 16, tolerance)) &&
        (cells.length < Number(grid.style.getPropertyValue("--gallery-columns")) || same(cells.at(-1).right, rect.right)));
      return { width: innerWidth, height: innerHeight, scale: devicePixelRatio,
        contiguous, rows: rows.length, tiles: grid.querySelectorAll("[aria-posinset]").length,
        fullWidth: same(gridRect.left, scroller.getBoundingClientRect().left)
          && same(gridRect.width, scroller.clientWidth, 1) && scroller.scrollWidth === scroller.clientWidth };
    })()`);
    if (!geometry.contiguous || !geometry.fullWidth || !geometry.tiles || geometry.tiles >= count) {
      throw new Error(`Gallery geometry failed: ${JSON.stringify(geometry)}`);
    }
    sizes.push([geometry.width, geometry.height, geometry.scale]);
  }
  for (const [width, height] of dimensions) {
    await nativeWindow(pid, `[ProfileWindow]::SetWindowPos($window, [IntPtr]::Zero, 0, 0, ${width}, ${height}, 22) | Out-Null`);
    await verify();
  }
  if (new Set(sizes.map(size => size[0])).size < 4) throw new Error("The native window widths did not change");
  await nativeWindow(pid, `
    foreach ($width in (800..1480 | Where-Object { $_ % 40 -eq 0 })) {
      [ProfileWindow]::SetWindowPos($window, [IntPtr]::Zero, 0, 0, $width, 680, 22) | Out-Null
      Start-Sleep -Milliseconds 30
    }
  `);
  await verify();
  await nativeWindow(pid, "[ProfileWindow]::ShowWindowAsync($window, 3) | Out-Null");
  await verify();
  await nativeWindow(pid, "[ProfileWindow]::ShowWindowAsync($window, 9) | Out-Null");
  await nativeWindow(pid, "[ProfileWindow]::SetWindowPos($window, [IntPtr]::Zero, 0, 0, 960, 680, 22) | Out-Null");
  return sizes;
}

async function galleryContextMenu(page, evaluate, count) {
  const first = () => evaluate(`(() => {
    const tile = document.querySelector(".wallpaper-tile");
    const before = tile.getBoundingClientRect();
    return { x: before.left + before.width / 2, y: before.bottom - 24, width: before.width, height: before.height };
  })()`);
  const point = await first();
  await page.send("Input.dispatchMouseEvent", { type: "mouseMoved", x: point.x, y: point.y });
  await retry(() => evaluate('getComputedStyle(document.querySelector(".wallpaper-overlay")).opacity === "1"'));
  if (JSON.stringify(point) !== JSON.stringify(await first())) throw new Error("Hover changed tile dimensions");
  await retry(() => evaluate(`document.querySelector('[aria-label="Preview unavailable"]') !== null`));
  await retry(() => evaluate(`document.querySelector('[data-wallpaper="fixture:${count - 2}"] img')?.naturalHeight >
    document.querySelector('[data-wallpaper="fixture:${count - 2}"] img')?.naturalWidth`));
  await evaluate(`document.querySelector(".wallpaper-tile").dispatchEvent(new MouseEvent("contextmenu", {
    bubbles: true, cancelable: true, clientX: innerWidth - 1, clientY: innerHeight - 1,
  }))`);
  await retry(() => evaluate(`(() => {
    const menu = document.querySelector('[role="menu"]');
    if (!menu) return false;
    const rect = menu.getBoundingClientRect();
    return rect.left >= 0 && rect.top >= 0 && rect.bottom <= innerHeight && rect.right <= innerWidth;
  })()`));
  await page.send("Input.dispatchKeyEvent", { type: "keyDown", key: "ArrowDown", code: "ArrowDown", windowsVirtualKeyCode: 40 });
  if (!await evaluate(`document.activeElement.textContent === "Add to collection"`)) throw new Error("Menu keyboard navigation failed");
  await page.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
  await retry(() => evaluate(`document.querySelector('[role="menu"]') === null`));
  if (process.env.WALLFLOW_PROFILE_SCREENSHOT) {
    await page.send("Input.dispatchMouseEvent", { type: "mouseMoved", x: 10, y: 10 });
    await evaluate("document.activeElement.blur()");
    await wait(160);
    const screenshot = await page.send("Page.captureScreenshot", { format: "png" });
    writeFileSync(process.env.WALLFLOW_PROFILE_SCREENSHOT, Buffer.from(screenshot.data, "base64"));
  }
}

function fileUsage(folder) {
  if (!existsSync(folder)) return { files: 0, bytes: 0 };
  const files = readdirSync(folder, { recursive: true, withFileTypes: true }).filter(entry => entry.isFile());
  return { files: files.length, bytes: files.reduce((sum, file) => sum + statSync(join(file.parentPath, file.name)).size, 0) };
}

async function smoke(page, evaluate) {
  const click = text => evaluate(`[...document.querySelectorAll('button')].find(e => e.textContent.trim() === ${JSON.stringify(text)}).click()`);
  const invoke = (name, args = {}) => evaluate(
    `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(name)}, ${JSON.stringify(args)})`, true,
  );
  const assert = (condition, message) => { if (!condition) throw new Error(message); };
  await evaluate('document.querySelector("main").scrollTop = 0');
  await retry(() => evaluate(`document.querySelector('[aria-posinset="1"]') !== null`));
  const edge = await evaluate(`(() => {
    const cards = document.querySelectorAll("[aria-posinset]");
    const last = cards[cards.length - 1];
    const buttons = last.querySelectorAll("button:enabled");
    buttons[buttons.length - 1].focus({ preventScroll: true });
    return Number(last.getAttribute("aria-posinset"));
  })()`);
  const tabKey = { key: "Tab", code: "Tab", windowsVirtualKeyCode: 9 };
  await page.send("Input.dispatchKeyEvent", { type: "keyDown", ...tabKey });
  await page.send("Input.dispatchKeyEvent", { type: "keyUp", ...tabKey });
  await retry(() => evaluate(
    `Number(document.activeElement.closest("[aria-posinset]")?.getAttribute("aria-posinset")) === ${edge + 1}`,
  ));
  await evaluate('document.querySelector("main").scrollTop = 0');
  await retry(() => evaluate(`document.querySelector('[aria-posinset="1"]') !== null`));
  const hasGallery = await evaluate(`document.querySelector(".wallpaper-grid") !== null`);
  const openMenu = async () => {
    await evaluate(`document.querySelector(".wallpaper-tile").dispatchEvent(new MouseEvent("contextmenu", {
      bubbles: true, cancelable: true, clientX: 400, clientY: 280,
    }))`);
    await retry(() => evaluate(`document.querySelector('[role="menu"]') !== null`));
  };
  if (hasGallery) {
    await openMenu();
    await click("Add to collection");
  } else {
    await evaluate(`document.querySelector('[aria-label="Add to collection"]').click()`);
  }
  await click("New collection");
  await evaluate(`(() => {
    const input = document.querySelector("dialog input[type=text]");
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(input, "WebView smoke test");
    input.dispatchEvent(new Event("input", { bubbles: true }));
  })()`);
  await click("Save");
  const group = await retry(async () => (await invoke("get_collections")).find(c => c.name === "WebView smoke test"));
  assert(group.count === 1, "The Add to collection dialog did not save the membership");
  if (hasGallery) {
    await openMenu();
    await click("Wallpaper details");
    await retry(() => evaluate(`document.querySelector('dialog')?.textContent.includes("WebView smoke test")`));
    await click("Close");
  }
  await click("Collections");
  await retry(() => evaluate("document.querySelector('.collection-cover') !== null"));
  await evaluate("document.querySelector('.collection-cover').click()");
  await retry(() => evaluate(`document.querySelector('[aria-posinset="1"]') !== null`));
  const currentItem = (await invoke("get_collection_wallpapers", { id: group.id, offset: 0 })).items[0];
  await click("Rotate this collection");
  await retry(async () => (await invoke("get_status")).settings.rotation_mode === "collection");
  const collectionStart = performance.now();
  const changed = await invoke("change_now");
  const collectionChangeMs = Math.round(performance.now() - collectionStart);
  assert(changed.current.id === currentItem.id, "Offline collection rotation chose a different wallpaper");
  if (hasGallery) {
    await evaluate(`document.querySelector('.wallpaper-tile [aria-label="Remove from favorites"]').click()`);
    await retry(async () => (await invoke("get_collection_wallpapers", { id: group.id, offset: 0 })).total === 0);
    await click("Trash");
    await retry(() => evaluate(`document.querySelector(".wallpaper-tile button")?.textContent === "Restore"`));
    await click("Restore");
    await retry(async () => (await invoke("get_collection_wallpapers", { id: group.id, offset: 0 })).total === 1);
  } else {
    await invoke("toggle_favorite", { id: currentItem.id, favorite: false });
    assert((await invoke("get_collection_wallpapers", { id: group.id, offset: 0 })).total === 0,
      "Moving a wallpaper to Trash did not hide its membership");
    await invoke("toggle_favorite", { id: currentItem.id, favorite: true });
    assert((await invoke("get_collection_wallpapers", { id: group.id, offset: 0 })).total === 1,
      "Restoring a wallpaper did not restore its membership");
  }
  const dynamic = await invoke("save_settings", {
    settings: { ...changed.settings, rotation_mode: "dynamic", adaptive_appearance: true, personalized: true },
  });
  assert(dynamic.cycle_status !== null, "Dynamic Cycle did not report a period");
  const fixed = [...dynamic.settings.cycle.sources];
  fixed[dynamic.cycle_status.active] = { kind: "wallpaper", id: "fixture:1" };
  await invoke("save_settings", { settings: { ...dynamic.settings, cycle: { ...dynamic.settings.cycle, sources: fixed } } });
  const fixedPeriodStart = performance.now();
  const period = await invoke("change_now");
  const fixedPeriodChangeMs = Math.round(performance.now() - fixedPeriodStart);
  assert(period.current.id === "fixture:1", "A fixed period source lost precedence");
  const accent = await invoke("get_adaptive_accent");
  assert(/^#[0-9a-f]{6}$/.test(accent?.light) && /^#[0-9a-f]{6}$/.test(accent?.dark), "No adaptive accents");
  const manual = await invoke("set_wallpaper_by_id", { id: "fixture:2" });
  assert(manual.current.id === "fixture:2" && manual.settings.next_change_at === period.settings.next_change_at,
    "Manual selection did not hold until the next period");
  const custom = await invoke("set_default_wallpaper", { sourcePath: resolve(image) });
  assert(custom.settings.default_wallpaper_path?.endsWith("default.jpg"), "Custom default was not saved");
  const defaultStatus = await invoke("use_default_wallpaper");
  assert(defaultStatus.current === null, "Custom default could not be applied");
  await invoke("save_settings", { settings: { ...period.settings, rotation_mode: "interval", source_mode: "automatic" } });
  const automaticStart = performance.now();
  await invoke("change_now");
  const automaticOfflineMs = Math.round(performance.now() - automaticStart);
  await invoke("reset_taste");
  await invoke("edit_collection", { editRequest: { kind: "delete", id: group.id } });
  assert((await invoke("get_favorites_page", { offset: 0 })).total > 0, "Reset or collection deletion affected favorites");
  return { collectionChangeMs, fixedPeriodChangeMs, automaticOfflineMs };
}

async function processStats(ids) {
  const command = `Get-Process -Id ${ids.join(",")} -ErrorAction SilentlyContinue | ` +
    "Select-Object Id,CPU,WorkingSet64 | ConvertTo-Json -Compress";
  return new Promise(resolve => {
    const child = spawn("powershell.exe", ["-NoProfile", "-Command", command], { windowsHide: true });
    let output = "";
    child.stdout.on("data", data => { output += data; });
    child.once("close", () => {
      const rows = JSON.parse(output || "[]");
      const processes = Array.isArray(rows) ? rows : [rows];
      const totals = processes.reduce((sum, row) => ({
        cpu: sum.cpu + (row.CPU ?? 0), bytes: sum.bytes + row.WorkingSet64,
      }), { cpu: 0, bytes: 0 });
      resolve({ ...totals, appCpu: processes.find(row => row.Id === ids[0])?.CPU ?? 0 });
    });
  });
}

for (const count of sizes) {
  seed(count);
  const start = performance.now();
  const app = spawn(resolve(executable), [], {
    env: {
      ...process.env,
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port} --disable-background-timer-throttling` +
        (process.env.WALLFLOW_PROFILE_SCALE ? ` --force-device-scale-factor=${Number(process.env.WALLFLOW_PROFILE_SCALE)}` : ""),
    },
    stdio: "ignore",
  });
  let page, browser;
  try {
    const targets = await retry(async () => {
      const response = await fetch(`${endpoint}/json/list`);
      const tabs = await response.json();
      return tabs.find(tab => tab.type === "page" && tab.url.includes("tauri.localhost"));
    });
    page = await connect(targets.webSocketDebuggerUrl);
    page.listen();
    const evaluate = async (expression, awaitPromise = false) => {
      const response = await page.send("Runtime.evaluate", { expression, awaitPromise, returnByValue: true });
      if (response.exceptionDetails) throw new Error(response.exceptionDetails.text);
      return response.result.value;
    };
    await page.send("Page.bringToFront");
    await retry(() => evaluate("document.querySelector('main h1')?.textContent === 'Overview'"));
    const startupMs = Math.round(performance.now() - start);
    await wait(1000);
    await page.send("Performance.enable");
    await page.send("Network.enable");
    const version = await (await fetch(`${endpoint}/json/version`)).json();
    browser = await connect(version.webSocketDebuggerUrl);
    const ids = async () => [app.pid, ...(await browser.send("SystemInfo.getProcessInfo")).processInfo.map(p => p.id)];
    const initial = await processStats(await ids());
    const idleStarted = performance.now();
    await wait(4000);
    const idle = await processStats(await ids());
    const idleSeconds = (performance.now() - idleStarted) / 1000;
    const favoritesStart = performance.now();
    await evaluate("[...document.querySelectorAll('.nav-item')].find(e => e.textContent === 'Favorites').click()");
    await retry(() => evaluate(`document.querySelector("${tileSelector}") !== null`));
    const favoritesMs = Math.round(performance.now() - favoritesStart);
    if (variant === "v2-gallery") {
      const hover = await evaluate(`(() => {
        const tile = document.querySelector(".wallpaper-tile").getBoundingClientRect();
        return { x: tile.left + tile.width / 2, y: tile.top + tile.height / 2 };
      })()`);
      await page.send("Input.dispatchMouseEvent", { type: "mouseMoved", ...hover });
    }
    const scroll = await evaluate(`(${scrollSample})(3, "${tileSelector}")`, true);
    const browsing = await processStats(await ids());
    const metrics = Object.fromEntries((await page.send("Performance.getMetrics")).metrics.map(m => [m.name, m.value]));
    const assets = page.events.filter(event => event.method === "Network.requestWillBeSent")
      .map(event => event.params.request.url);
    await evaluate("document.querySelector('main').scrollTop = 0");
    const firstImageStart = performance.now();
    const previewWidth = await retry(() => evaluate(`document.querySelector("${tileSelector} img")?.naturalWidth`));
    const firstPreviewAfterScrollMs = Math.round(performance.now() - firstImageStart);
    const columns = await evaluate(`new Set([...document.querySelectorAll("${tileSelector}")].slice(0, 3)
      .map(tile => Math.round(tile.getBoundingClientRect().left))).size`);
    if (columns < 2) throw new Error("The gallery did not render multiple columns.");
    const warm = await evaluate(`(${scrollSample})(3, "${tileSelector}")`, true);
    const database = await evaluate(`(async () => {
      const start = performance.now();
      const result = await window.__TAURI_INTERNALS__.invoke(${JSON.stringify(variant === "baseline" ? "get_favorites" : "get_favorites_page")}, {offset: 0});
      return { ms: +(performance.now() - start).toFixed(1), records: (result.items ?? result).length };
    })()`, true);
    await evaluate("document.querySelector('main').scrollTop = 1e9");
    const bottom = await retry(() => evaluate(variant === "baseline"
      ? `document.querySelectorAll(".tile").length === ${count}`
      : `document.querySelector('[aria-posinset="${count}"]') !== null`));
    const restoration = await evaluate(`(async () => {
      const main = document.querySelector("main");
      const top = main.scrollTop;
      const go = label => [...document.querySelectorAll(".nav-item")].find(button => button.textContent === label).click();
      const frames = () => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      go("History");
      await frames();
      const history = main.scrollTop;
      go("Favorites");
      await frames();
      return { top, history, restoredTop: main.scrollTop };
    })()`, true);
    const restored = Math.abs(restoration.top - restoration.restoredTop) < 3;
    if (variant !== "baseline" && !restored) {
      throw new Error(`Favorites scroll restoration failed: ${JSON.stringify(restoration)}`);
    }
    const previews = fileUsage(join(folder, "previews"));
    let smokeTimings, gallerySizes;
    if (variant === "v2-gallery") {
      await evaluate("document.querySelector('main').scrollTop = 0");
      gallerySizes = await galleryLayout(page, evaluate, count, app.pid);
      await galleryContextMenu(page, evaluate, count);
    }
    if (process.env.WALLFLOW_PROFILE_SMOKE === "1" && count === sizes[0] && variant !== "baseline") {
      smokeTimings = await smoke(page, evaluate);
    }
    const thumbnailMs = variant === "baseline" ? null : await evaluate(`(async () => {
      const start = performance.now();
      await window.__TAURI_INTERNALS__.invoke("get_thumbnail", {id: "fixture:${Math.ceil(count / 2)}", repair: true});
      return Math.round(performance.now() - start);
    })()`, true);
    console.log(JSON.stringify({
      variant, count, startupMs, favoritesMs, ...scroll, warmFps: warm.fps, warmP95FrameMs: warm.p95FrameMs,
      bottom, restored, columns, previewWidth, firstPreviewAfterScrollMs, database, previews, thumbnailMs, smokeTimings, gallerySizes,
      idleCpuCorePercent: +((idle.cpu - initial.cpu) * 100 / idleSeconds).toFixed(1),
      idleAppCpuCorePercent: +((idle.appCpu - initial.appCpu) * 100 / idleSeconds).toFixed(2),
      idleWorkingSetMiB: Math.round(idle.bytes / 1048576),
      browseWorkingSetMiB: Math.round(browsing.bytes / 1048576),
      jsHeapMiB: +(metrics.JSHeapUsedSize / 1048576).toFixed(1),
      nodes: metrics.Nodes,
      assetRequests: assets.filter(url => url.includes("asset.localhost")).length,
      externalRequests: assets.filter(url => !/tauri\.localhost|asset\.localhost/.test(url)).length,
    }));
  } finally {
    page?.close();
    browser?.close();
    app.kill();
    await wait(1250);
  }
}
