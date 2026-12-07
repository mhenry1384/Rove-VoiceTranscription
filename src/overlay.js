const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const pill = document.getElementById("pill");
const message = document.getElementById("message");
const timer = document.getElementById("timer");
const canvas = document.getElementById("wave");
const ctx = canvas.getContext("2d");

const BAR_WIDTH = 3;
const BAR_GAP = 2;
let levels = [];
let smoothed = 0;
let startedAt = 0;
let timerId = 0;

function fitCanvas() {
  const ratio = window.devicePixelRatio || 1;
  const rect = canvas.getBoundingClientRect();
  canvas.width = Math.max(1, Math.round(rect.width * ratio));
  canvas.height = Math.max(1, Math.round(rect.height * ratio));
  ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
  draw();
}

function barCount() {
  return Math.floor(canvas.getBoundingClientRect().width / (BAR_WIDTH + BAR_GAP));
}

function draw() {
  const { width, height } = canvas.getBoundingClientRect();
  ctx.clearRect(0, 0, width, height);
  ctx.fillStyle = "#f2f2f4";
  const count = barCount();
  const shown = levels.slice(-count);
  const offset = width - shown.length * (BAR_WIDTH + BAR_GAP);
  shown.forEach((level, i) => {
    const h = Math.max(3, level * (height - 4));
    const x = offset + i * (BAR_WIDTH + BAR_GAP);
    const y = (height - h) / 2;
    ctx.beginPath();
    ctx.roundRect(x, y, BAR_WIDTH, h, BAR_WIDTH / 2);
    ctx.fill();
  });
}

function tick() {
  const seconds = Math.floor((Date.now() - startedAt) / 1000);
  timer.textContent = `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
}

function setState({ state, text }) {
  pill.dataset.state = state;
  clearInterval(timerId);
  if (state === "recording") {
    levels = new Array(barCount()).fill(0);
    smoothed = 0;
    startedAt = Date.now();
    tick();
    timerId = setInterval(tick, 250);
    requestAnimationFrame(fitCanvas);
    return;
  }
  message.replaceChildren();
  if (state === "transcribing") {
    message.textContent = "Transcribing…";
  } else if (state === "pending") {
    message.append("Click in a text box to paste · Esc to discard");
    const preview = document.createElement("small");
    preview.textContent = text;
    message.append(preview);
  } else if (state === "done") {
    message.textContent = text || "Pasted";
  } else {
    message.textContent = text;
    message.title = text;
  }
}

listen("overlay", (event) => setState(event.payload));

listen("level", (event) => {
  // Peak amplitude 0..1; a square root makes quiet speech visible.
  const level = Math.min(1, Math.sqrt(event.payload) * 1.4);
  smoothed = Math.max(level, smoothed * 0.6);
  levels.push(smoothed);
  if (levels.length > 400) levels.splice(0, levels.length - 400);
  draw();
});

document.getElementById("stop").addEventListener("click", () => invoke("overlay_stop"));
document.getElementById("cancel").addEventListener("click", () => invoke("overlay_cancel"));
window.addEventListener("resize", fitCanvas);
fitCanvas();
