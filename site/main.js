// Starts the scene when the page may move, and draws only when something changes.

import { copyButtons } from "./copy.js";
import "./live.js";

const root = document.documentElement;
const stage = document.querySelector(".stage");
const canvas = stage.querySelector("canvas");
const tags = stage.querySelector(".tags");
const steps = [...stage.querySelectorAll(".step")];
const button = document.querySelector(".motion");
const dark = matchMedia("(prefers-color-scheme: dark)");

const INTRO = 2.6; // seconds until all dots stand
const CALM = 3.4; // seconds until the last movement that nobody asked for fades out
// From good to simple. A slow computer goes down one line at a time, and then gets the pictures.
const LEVELS = [2, 1.25, 1]; // pixels of the drawing for each pixel of the page
const SLOW = 28; // milliseconds between two frames

if (root.classList.contains("moving")) start().catch(showPictures);
copyButtons(document.querySelectorAll("pre.command"));
motionButton();

function showPictures(reason) {
  if (reason) console.info("The page shows pictures:", reason.message ?? reason);
  root.classList.replace("moving", "still");
  motionButton();
}

async function start() {
  const load = async (name) => {
    const answer = await fetch(name);
    if (!answer.ok) throw new Error(`${name}: ${answer.status}`);
    return answer;
  };
  const [{ makeScene }, bytes, model, facts] = await Promise.all([
    import("./scene.js"),
    load("orders.bin").then((answer) => answer.arrayBuffer()),
    load("goose.bin").then((answer) => answer.arrayBuffer()),
    load("goose.json").then((answer) => answer.json()),
  ]);
  const scene = await makeScene(canvas, new Uint8Array(bytes), model, facts);
  if (!scene) throw new Error("no fast WebGL 2");

  const state = {
    step: 0, rise: 0, surface: 0, wave: 1, honk: 0, time: 0,
    turn: [0, 0], look: [0, 0], touch: [0, 0, 0], shift: [0, 0], room: 1, width: 0, height: 0,
    theme: readTheme(),
  };
  const aim = { step: scrollStep(), look: [0, 0], touch: [0, 0, 0], awake: 0 };
  state.step = aim.step;
  let level = innerWidth < 760 ? 1 : 0;
  let running = false, visible = true, stopped = false, last = 0, begun = 0, slow = [];

  function fit() {
    const scale = Math.min(devicePixelRatio, LEVELS[level]);
    state.width = canvas.width = Math.round(canvas.clientWidth * scale);
    state.height = canvas.height = Math.round(canvas.clientHeight * scale);
    const style = getComputedStyle(stage), read = (name) => Number(style.getPropertyValue(name));
    state.shift = [read("--shift-x"), read("--shift-y")];
    state.room = read("--room");
    wake();
  }

  function wake() {
    if (running || stopped || !visible || document.hidden) return;
    running = true;
    last = 0;
    requestAnimationFrame(frame);
  }

  function frame(now) {
    running = false;
    if (stopped) return;
    begun ||= now;
    const passed = last ? now - last : 16;
    last = now;
    const seconds = Math.min(passed, 50) / 1000, age = (now - begun) / 1000;
    const busy = advance(seconds, age);
    const matrix = scene.draw(state);
    showTags(scene.labels(matrix));
    if (tooSlow(passed)) return;
    if (busy && visible && !document.hidden) {
      running = true;
      requestAnimationFrame(frame);
    }
  }

  /** Moves everything toward its aim. It gives false when all of it has arrived. */
  function advance(seconds, age) {
    let busy = false;
    const follow = (value, to, speed, near = 0.0004) => {
      const next = value + (to - value) * (1 - Math.exp(-seconds * speed));
      if (Math.abs(to - next) < near) return to;
      busy = true;
      return next;
    };
    state.time += seconds;
    state.step = follow(state.step, aim.step, 7);
    for (const i of [0, 1]) {
      state.look[i] = follow(state.look[i], aim.look[i], 4);
      state.turn[i] = state.look[i] * [0.42, -0.16][i];
    }
    for (const i of [0, 1, 2]) state.touch[i] = follow(state.touch[i], aim.touch[i], i < 2 ? 9 : 4);

    // Whoever comes back to the middle of the page does not wait for the opening.
    const opening = state.step > 0.6 ? INTRO : age;
    state.rise = Math.min(opening / INTRO, 1);
    const up = Math.min(Math.max((opening - 0.35) / 1.5, 0), 1);
    state.surface = 1 + 2.2 * (up - 1) ** 3 + 1.2 * (up - 1) ** 2;
    const hello = Math.min(Math.max((age - 1.7) / 1.6, 0), 1);
    state.honk = Math.max(Math.sin(hello * Math.PI * 4), 0); // it honks twice

    aim.awake = Math.max(aim.awake - seconds, 0);
    const lively = state.step < 1 && (age < CALM || aim.awake > 0);
    state.wave = follow(state.wave, lively ? 1 : 0, 3, 0.02);
    return busy || lively || age < CALM;
  }

  /** Lowers the quality after a slow second. */
  function tooSlow(passed) {
    if (passed > 250) return false; // the tab was away
    slow.push(passed);
    if (slow.length < 40) return false;
    const middle = slow.sort((a, b) => a - b)[20];
    slow = [];
    if (middle < SLOW) return false;
    if (++level < LEVELS.length) {
      fit();
      return false;
    }
    stop();
    showPictures("this computer draws too slowly");
    return true;
  }

  function stop() {
    stopped = true;
    scene.gl.getExtension("WEBGL_lose_context")?.loseContext();
  }

  function showTags(labels) {
    const seen = Math.min(Math.max((state.step - 3.55) * 3, 0), 1);
    tags.style.opacity = seen;
    if (!seen) return;
    labels.forEach(({ x, y }, i) => {
      tags.children[i].style.transform =
        `translate(${x * canvas.clientWidth}px, ${y * canvas.clientHeight}px) translate(-50%, -100%)`;
    });
  }

  function makeTags() {
    const money = new Intl.NumberFormat("en", { notation: "compact", maximumFractionDigits: 0 });
    for (const { name, revenue, first } of scene.labels(new Float32Array(16).fill(1))) {
      const tag = document.createElement("span"), value = document.createElement("b");
      value.textContent = money.format(revenue).toLowerCase();
      tag.append(value, name);
      tag.classList.toggle("first", first);
      tags.append(tag);
    }
  }

  makeTags();
  fit();
  new ResizeObserver(fit).observe(canvas);
  new IntersectionObserver(([entry]) => {
    visible = entry.isIntersecting;
    wake();
  }).observe(canvas);
  addEventListener("scroll", () => {
    aim.step = scrollStep();
    aim.touch[2] = 0;
    wake();
  }, { passive: true });
  document.addEventListener("visibilitychange", wake);
  const paint = () => {
    state.theme = readTheme();
    wake();
  };
  dark.addEventListener("change", paint);
  addEventListener("themechange", paint);
  stage.addEventListener("pointermove", (event) => {
    if (event.pointerType !== "mouse") return;
    const box = canvas.getBoundingClientRect();
    const x = ((event.clientX - box.left) / box.width) * 2 - 1, y = 1 - ((event.clientY - box.top) / box.height) * 2;
    aim.look = [x, y];
    aim.awake = 1.2;
    const place = state.step < 2 ? scene.floorAt(x, y, state) : null;
    if (place && !state.touch[2]) state.touch.splice(0, 2, ...place);
    aim.touch = place ? [...place, 1] : [aim.touch[0], aim.touch[1], 0];
    wake();
  });
  stage.addEventListener("pointerleave", () => {
    aim.look = [0, 0];
    aim.touch[2] = 0;
    wake();
  });
  canvas.addEventListener("webglcontextlost", () => {
    if (stopped) return;
    stopped = true;
    showPictures("the graphics card took its memory back");
  });
}

/** The step at the middle of the window, with the way to the next one as a fraction. */
function scrollStep() {
  const middle = innerHeight / 2;
  const centers = steps.map((step) => {
    const box = step.getBoundingClientRect();
    return box.top + box.height / 2;
  });
  const next = centers.findIndex((center) => center > middle);
  if (next === 0) return 0;
  if (next < 0) return steps.length - 1;
  const way = (middle - centers[next - 1]) / (centers[next] - centers[next - 1]);
  // Each step rests for a part of the way, so that its text can be read.
  return next - 1 + Math.min(Math.max((way - 0.2) / 0.6, 0), 1);
}

function readTheme() {
  const style = getComputedStyle(root);
  const color = (name) => {
    const hex = style.getPropertyValue(name).trim();
    return [1, 3, 5].map((i) => {
      const c = parseInt(hex.slice(i, i + 2), 16) / 255;
      return c < 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
    });
  };
  return {
    base: color("--base"), low: color("--low"), high: color("--high"), hot: color("--hot"),
    night: root.dataset.theme ? root.dataset.theme === "dark" : dark.matches,
  };
}

function motionButton() {
  const still = root.classList.contains("still");
  button.textContent = still ? "Show the page in 3D" : "Show still pictures";
  button.onclick = () => {
    try {
      localStorage.setItem("motion", still ? "3d" : "still");
    } catch {
      // The choice is then valid until the next visit.
    }
    location.reload();
  };
}
