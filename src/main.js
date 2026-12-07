const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const { getVersion } = window.__TAURI__.app;

const isMac = navigator.userAgent.includes("Mac");
const alt = isMac ? "Option" : "Alt";
const ctrl = isMac ? "Control" : "Ctrl";

// Macs have no Right Control key, so offer Right Command there instead.
const HOTKEYS = [
  ["right_alt", `Right ${alt}`],
  isMac ? ["right_cmd", "Right Command"] : ["right_ctrl", "Right Ctrl"],
  ["right_shift", "Right Shift"],
  ["double_left_ctrl", `Double-tap Left ${ctrl}`],
  isMac ? ["double_right_cmd", "Double-tap Right Command"] : ["double_right_ctrl", "Double-tap Right Ctrl"],
  ["double_left_shift", "Double-tap Left Shift"],
  ["double_left_alt", `Double-tap Left ${alt}`],
  ["combo", "Key combination…"],
];

const $ = (id) => document.getElementById(id);
const status = $("status");
let settings = null;
let saveTimer = 0;

function showStatus(text, isError = false) {
  status.textContent = text;
  status.classList.toggle("error", isError);
}

function fillSelect(select, options, value) {
  select.replaceChildren(
    ...options.map(([v, label]) => {
      const o = document.createElement("option");
      o.value = v;
      o.textContent = label;
      return o;
    }),
  );
  select.value = value;
}

function readForm() {
  return {
    ...settings,
    apiKey: $("api-key").value.trim(),
    model: $("model").value.trim() || "gemini-flash-latest",
    hotkey: $("hotkey").value,
    hotkeyMode: document.querySelector('input[name="mode"]:checked')?.value || "toggle",
    combo: $("combo").value.trim(),
    pasteMode: document.querySelector('input[name="paste"]:checked')?.value || "smart",
    restoreClipboard: $("restore").checked,
    extraInstructions: $("extra").value,
    microphone: $("microphone").value,
  };
}

async function save() {
  clearTimeout(saveTimer);
  settings = readForm();
  $("combo-field").hidden = settings.hotkey !== "combo";
  try {
    await invoke("save_settings", { settings });
    showStatus("Saved");
  } catch (e) {
    showStatus(String(e), true);
  }
}

function saveSoon() {
  clearTimeout(saveTimer);
  saveTimer = setTimeout(save, 600);
}

function formatTime(seconds) {
  const d = new Date(seconds * 1000);
  const today = new Date().toDateString() === d.toDateString();
  return today
    ? d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })
    : d.toLocaleString([], { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });
}

async function loadHistory() {
  const items = await invoke("get_history");
  const list = $("history");
  if (!items.length) {
    const li = document.createElement("li");
    li.className = "empty";
    li.textContent = "Nothing yet. Press your shortcut and start talking.";
    list.replaceChildren(li);
    $("clear-history").hidden = true;
    return;
  }
  $("clear-history").hidden = false;
  list.replaceChildren(
    ...items.map((item, index) => {
      const li = document.createElement("li");
      const text = document.createElement("span");
      text.className = "text";
      text.textContent = item.text;
      const time = document.createElement("span");
      time.className = "time";
      time.textContent = formatTime(item.time);
      const copy = document.createElement("button");
      copy.type = "button";
      copy.className = "small";
      copy.textContent = "Copy";
      copy.addEventListener("click", async () => {
        try {
          await invoke("copy_history", { index });
          copy.textContent = "Copied";
          setTimeout(() => (copy.textContent = "Copy"), 1200);
        } catch (e) {
          showStatus(String(e), true);
        }
      });
      li.append(text, time, copy);
      return li;
    }),
  );
}

async function loadMicrophones() {
  const names = await invoke("list_microphones");
  const options = [["", "System default"], ...names.map((n) => [n, n])];
  if (settings.microphone && !names.includes(settings.microphone)) {
    options.push([settings.microphone, `${settings.microphone} (not connected)`]);
  }
  fillSelect($("microphone"), options, settings.microphone);
}

async function loadModels() {
  const button = $("load-models");
  button.disabled = true;
  showStatus("Checking key…");
  try {
    const models = await invoke("list_models", { apiKey: $("api-key").value });
    $("models").replaceChildren(
      ...["gemini-flash-latest", "gemini-flash-lite-latest", ...models].map((m) => {
        const o = document.createElement("option");
        o.value = m;
        return o;
      }),
    );
    showStatus(`Key works · ${models.length} models`);
    $("model").focus();
  } catch (e) {
    showStatus(String(e), true);
  } finally {
    button.disabled = false;
  }
}

async function init() {
  getVersion().then((v) => ($("version").textContent = `v${v.split(".")[0]}`));
  settings = await invoke("get_settings");

  $("api-key").value = settings.apiKey;
  $("model").value = settings.model;
  fillSelect($("hotkey"), HOTKEYS, settings.hotkey);
  $("combo").value = settings.combo;
  $("combo-field").hidden = settings.hotkey !== "combo";
  document.querySelector(`input[name="mode"][value="${settings.hotkeyMode}"]`)?.click();
  document.querySelector(`input[name="paste"][value="${settings.pasteMode}"]`)?.click();
  $("restore").checked = settings.restoreClipboard;
  $("extra").value = settings.extraInstructions;
  $("autostart").checked = await invoke("get_autostart");

  await Promise.all([loadHistory(), loadMicrophones()]);

  for (const el of document.querySelectorAll("select, input[type=radio], input#restore")) {
    el.addEventListener("change", save);
  }
  for (const el of [$("api-key"), $("model"), $("combo"), $("extra")]) {
    el.addEventListener("input", saveSoon);
    el.addEventListener("change", save);
  }
  $("hotkey").addEventListener("change", () => {
    if ($("hotkey").value === "combo") $("combo").focus();
  });
  $("autostart").addEventListener("change", async (e) => {
    try {
      await invoke("set_autostart", { enabled: e.target.checked });
      showStatus("Saved");
    } catch (err) {
      showStatus(String(err), true);
    }
  });
  $("toggle-key").addEventListener("click", () => {
    const input = $("api-key");
    const show = input.type === "password";
    input.type = show ? "text" : "password";
    $("toggle-key").textContent = show ? "Hide" : "Show";
  });
  $("key-link").addEventListener("click", (e) => {
    e.preventDefault();
    invoke("open_url", { url: "https://aistudio.google.com/apikey" });
  });
  $("load-models").addEventListener("click", loadModels);
  $("clear-history").addEventListener("click", async () => {
    await invoke("clear_history");
    loadHistory();
  });

  listen("history-changed", loadHistory);
  if (!settings.apiKey) $("api-key").focus();
}

init().catch((e) => showStatus(String(e), true));
