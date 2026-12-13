<script lang="ts">
import { type CamEvent, ptzMove } from "./lib/api";
import EventsPanel from "./lib/EventsPanel.svelte";
import { kindLabel } from "./lib/kinds";
import Pad from "./lib/Pad.svelte";
import PresetsPanel from "./lib/PresetsPanel.svelte";
import { canHevc, Player, type Quality, type Stats } from "./lib/player";
import RecordingsPanel from "./lib/RecordingsPanel.svelte";
import SettingsPanel from "./lib/SettingsPanel.svelte";

type Panel = "settings" | "events" | "recordings" | "presets" | null;
type Playback = { start: number; end: number; speed: number; t0: number; pos: number; paused: boolean };

let video: HTMLVideoElement;
let player: Player | undefined;
const hevc = canHevc();
let quality = $state<Quality>((localStorage.getItem("quality") as Quality) ?? "sd");
let conn = $state("idle");
let stats = $state<Stats | null>(null);
let muted = $state(true);
let showStats = $state(localStorage.getItem("stats") === "1");
let panel = $state<Panel>(location.hash === "#events" ? "events" : null);
let controls = $state(true);
let toast = $state<string | null>(null);
let liveEvents = $state<CamEvent[]>([]);
let banner = $state<CamEvent | null>(null);
let talking = $state(false);
let mic: MediaStream | undefined;

/** Push-to-talk: the microphone track is attached only while held. */
async function talkStart(e?: Event) {
  e?.preventDefault();
  if (talking || pb) return;
  talking = true;
  try {
    mic ??= await navigator.mediaDevices.getUserMedia({
      audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true, channelCount: 1 },
    });
    if (!talking) return; // released while the permission prompt was open
    await player?.talk?.replaceTrack(mic.getAudioTracks()[0] ?? null);
  } catch (err) {
    talking = false;
    error(`Microphone: ${(err as Error).message}`);
  }
}

function talkStop() {
  if (!talking) return;
  talking = false;
  player?.talk?.replaceTrack(null);
}
let hideTimer: ReturnType<typeof setTimeout>;

// Field of view used to turn screen distances into pan/tilt units.
const FOV_X = 90;
const FOV_Y = 50;

let pb = $state<Playback | null>(null);
let pbTimer: ReturnType<typeof setInterval> | undefined;

function connect() {
  if (pb && !pb.paused) player?.start({ start: Math.floor(pb.pos), end: pb.end, speed: pb.speed });
  else if (!pb) player?.start({ quality: quality === "hd" && hevc ? "hd" : "sd" });
}

$effect(() => {
  player = new Player(video, { state: (s) => (conn = s), stats: (s) => (stats = s) });
  connect();
  // Stop streaming in the background: saves battery and mobile data.
  const vis = () => {
    if (document.hidden) player?.stop();
    else connect();
  };
  document.addEventListener("visibilitychange", vis);
  const es = new EventSource("/api/events/live");
  es.onmessage = (m) => {
    const e: CamEvent = JSON.parse(m.data);
    liveEvents = [...liveEvents.filter((x) => x.id !== e.id), e];
    banner = e.end ? (banner?.id === e.id ? null : banner) : e;
  };
  return () => {
    document.removeEventListener("visibilitychange", vis);
    es.close();
    player?.stop();
  };
});

function setQuality(q: Quality) {
  quality = q;
  localStorage.setItem("quality", q);
  stats = null;
  connect();
}

function error(m: string) {
  toast = m;
  setTimeout(() => {
    if (toast === m) toast = null;
  }, 4000);
}

function poke() {
  controls = true;
  clearTimeout(hideTimer);
  hideTimer = setTimeout(() => (controls = panel !== null), 4000);
}

function toggleMute() {
  muted = !muted;
  video.muted = muted;
  if (!muted) video.play();
}

function fullscreen() {
  if (document.fullscreenElement) document.exitFullscreen();
  else
    document.documentElement.requestFullscreen({ navigationUI: "hide" }).then(() => {
      // Landscape lock works only in fullscreen on Android.
      (screen.orientation as ScreenOrientation & { lock?: (o: string) => Promise<void> })
        .lock?.("landscape")
        .catch(() => {});
    });
}

// Gestures on the picture. At 1×: drag moves the camera, double-tap centres it
// on a point. Pinch (or wheel) zooms digitally; while zoomed, drag pans the
// zoomed picture and double-tap goes back to 1×.
const MAX_ZOOM = 8;
let stage: HTMLElement;
let zoom = $state(1);
let tx = $state(0);
let ty = $state(0);
const pointers = new Map<number, { x: number; y: number }>();
let drag: { x: number; y: number; tx: number; ty: number } | null = null;
let pinch: { d: number; zoom: number; qx: number; qy: number } | null = null;
let gestured = false; // a pinch happened: the final lift must not move the camera

function clampPan() {
  const r = stage.getBoundingClientRect();
  const mx = ((zoom - 1) * r.width) / 2;
  const my = ((zoom - 1) * r.height) / 2;
  tx = Math.max(-mx, Math.min(mx, tx));
  ty = Math.max(-my, Math.min(my, ty));
}

/** Zooms to `z`, keeping the picture point under (px, py) where it is. */
function zoomAt(z: number, px: number, py: number) {
  const r = stage.getBoundingClientRect();
  const cx = px - r.left - r.width / 2;
  const cy = py - r.top - r.height / 2;
  const qx = (cx - tx) / zoom;
  const qy = (cy - ty) / zoom;
  zoom = Math.max(1, Math.min(MAX_ZOOM, z));
  tx = cx - zoom * qx;
  ty = cy - zoom * qy;
  clampPan();
}

function resetZoom() {
  zoom = 1;
  tx = 0;
  ty = 0;
}

function pinchState() {
  const [a, b] = [...pointers.values()];
  const r = stage.getBoundingClientRect();
  const mx = (a.x + b.x) / 2 - r.left - r.width / 2;
  const my = (a.y + b.y) / 2 - r.top - r.height / 2;
  return { d: Math.hypot(a.x - b.x, a.y - b.y), mx, my };
}

function down(e: PointerEvent) {
  video.setPointerCapture(e.pointerId);
  pointers.set(e.pointerId, { x: e.clientX, y: e.clientY });
  if (pointers.size === 2) {
    const { d, mx, my } = pinchState();
    pinch = { d, zoom, qx: (mx - tx) / zoom, qy: (my - ty) / zoom };
    drag = null;
    gestured = true;
  } else if (pointers.size === 1) {
    gestured = false;
    drag = { x: e.clientX, y: e.clientY, tx, ty };
  }
}

function move(e: PointerEvent) {
  if (!pointers.has(e.pointerId)) return;
  pointers.set(e.pointerId, { x: e.clientX, y: e.clientY });
  if (pinch && pointers.size === 2) {
    const { d, mx, my } = pinchState();
    zoom = Math.max(1, Math.min(MAX_ZOOM, (pinch.zoom * d) / pinch.d));
    tx = mx - zoom * pinch.qx;
    ty = my - zoom * pinch.qy;
    clampPan();
  } else if (drag && zoom > 1) {
    tx = drag.tx + (e.clientX - drag.x);
    ty = drag.ty + (e.clientY - drag.y);
    clampPan();
  }
}

function up(e: PointerEvent) {
  poke();
  pointers.delete(e.pointerId);
  if (pointers.size < 2) pinch = null;
  if (pointers.size === 1) {
    // One finger left after a pinch: carry on panning from here.
    const [p] = [...pointers.values()];
    drag = { x: p.x, y: p.y, tx, ty };
    return;
  }
  if (pointers.size > 0) return;
  const start = drag;
  drag = null;
  if (!start || gestured || zoom > 1 || pb) return;
  const r = stage.getBoundingClientRect();
  const dx = e.clientX - start.x;
  const dy = e.clientY - start.y;
  if (Math.hypot(dx, dy) < 24) return;
  ptzMove((-dx / r.width) * FOV_X, (dy / r.height) * FOV_Y).catch((err) => error(err.message));
}

function cancel(e: PointerEvent) {
  pointers.delete(e.pointerId);
  pinch = null;
  drag = null;
}

function wheel(e: WheelEvent) {
  e.preventDefault();
  zoomAt(zoom * Math.exp(-e.deltaY * 0.0015), e.clientX, e.clientY);
}

function dbl(e: MouseEvent) {
  if (zoom > 1) {
    resetZoom();
    return;
  }
  if (pb) return;
  const r = stage.getBoundingClientRect();
  const px = (e.clientX - r.left) / r.width - 0.5;
  const py = (e.clientY - r.top) / r.height - 0.5;
  ptzMove(px * FOV_X, -py * FOV_Y).catch((err) => error(err.message));
}

function zoomKey(factor: number) {
  const r = stage.getBoundingClientRect();
  zoomAt(zoom * factor, r.left + r.width / 2, r.top + r.height / 2);
}

function keyup(e: KeyboardEvent) {
  if (e.code === "Space") talkStop();
}

function key(e: KeyboardEvent) {
  if ((e.target as HTMLElement).closest("input,select,textarea")) return;
  const moves: Record<string, [number, number]> = {
    ArrowUp: [0, 8],
    ArrowDown: [0, -8],
    ArrowLeft: [-8, 0],
    ArrowRight: [8, 0],
  };
  const m = moves[e.key];
  if (m) {
    e.preventDefault();
    ptzMove(...m).catch((err) => error(err.message));
  } else if (e.key === "+" || e.key === "=") zoomKey(1.25);
  else if (e.key === "-") zoomKey(0.8);
  else if (e.key === "0") resetZoom();
  else if (e.key === "f") fullscreen();
  else if (e.key === "m") toggleMute();
  else if (e.key === "h" && hevc) setQuality(quality === "hd" ? "sd" : "hd");
  else if (e.key === "s") {
    showStats = !showStats;
    localStorage.setItem("stats", showStats ? "1" : "0");
  } else if (e.code === "Space" && !e.repeat) talkStart(e);
  else if (e.key === "Escape") panel = null;
}

const live = $derived(conn === "connected");

/** Starts SD playback at `start` (unix s); position advances with the clock. */
function play(start: number, end: number, speed = pb?.speed ?? 1) {
  pb = { start, end, speed, t0: performance.now(), pos: start, paused: false };
  clearInterval(pbTimer);
  pbTimer = setInterval(() => {
    if (!pb || pb.paused || conn !== "connected") return;
    pb.pos = Math.min(pb.end, pb.pos + 0.25 * pb.speed);
    if (pb.pos >= pb.end) backToLive();
  }, 250);
  if (window.innerWidth < 1100) panel = null;
  connect();
}

function backToLive() {
  clearInterval(pbTimer);
  pb = null;
  connect();
}

function togglePause() {
  if (!pb) return;
  pb.paused = !pb.paused;
  if (pb.paused) player?.stop();
  else connect();
}

const jump = (s: number) => pb && play(Math.max(pb.start - 86400, Math.min(pb.end - 1, pb.pos + s)), pb.end);
const clock = (t: number) =>
  new Date(t * 1000).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit", second: "2-digit" });
</script>

<svelte:window onkeydown={key} onkeyup={keyup} onmousemove={poke} onblur={talkStop} />

<main class:docked={panel !== null}>
  <section class="stage" class:hide={!controls && panel === null} bind:this={stage}>
    <!-- svelte-ignore a11y_media_has_caption -->
    <video
      bind:this={video}
      autoplay
      playsinline
      {muted}
      disablepictureinpicture
      style:transform={zoom > 1 ? `translate(${tx}px, ${ty}px) scale(${zoom})` : undefined}
      onpointerdown={down}
      onpointermove={move}
      onpointerup={up}
      onpointercancel={cancel}
      onwheel={wheel}
      ondblclick={dbl}
    ></video>

    {#if zoom > 1}
      <button type="button" class="zoompill" onclick={resetZoom} aria-label="Reset zoom">{zoom.toFixed(1)}×</button>
    {/if}

    {#if !live}
      <div class="status">{conn === "connecting" || conn === "new" ? "Connecting…" : conn}</div>
    {/if}

    <header class="top">
      {#if pb}
        <span class="pill pb">▶ {clock(pb.pos)} · {pb.speed}×</span>
      {:else}
        <span class="pill" class:live>{live ? "LIVE" : "…"}</span>
      {/if}
      {#if showStats && stats}
        <span class="pill mono"
          >{stats.codec} {stats.width}×{stats.height} · {stats.fps} fps · {stats.kbps} kb/s · buf
          {stats.bufferMs} ms</span
        >
      {/if}
    </header>

    {#if banner}
      <button type="button" class="banner" onclick={() => (panel = "events")}>
        {kindLabel(banner.kind).icon} {kindLabel(banner.kind).text}
      </button>
    {/if}

    {#if !pb}
      <div class="pad-slot"><Pad onerror={error} /></div>
    {/if}

    <nav class="rail" aria-label="Controls">
      {#if hevc}
        <button
          type="button"
          class="txt"
          class:on={quality === "hd"}
          onclick={() => setQuality(quality === "hd" ? "sd" : "hd")}
          title="Quality (h)"
        >
          {quality === "hd" ? "4K" : "HD"}
        </button>
      {/if}
      <button type="button" onclick={toggleMute} title="Sound (m)" aria-label={muted ? "Unmute" : "Mute"}>
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <path
            d={muted
              ? "M4 9h4l5-4v14l-5-4H4zM16 9l5 6M21 9l-5 6"
              : "M4 9h4l5-4v14l-5-4H4zM16 8a5 5 0 0 1 0 8M18.5 5.5a9 9 0 0 1 0 13"}
          />
        </svg>
      </button>
      <button
        type="button"
        class:on={panel === "events"}
        onclick={() => (panel = panel === "events" ? null : "events")}
        aria-label="Events"
      >
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <path d="M6 8a6 6 0 0 1 12 0c0 7 3 8 3 8H3s3-1 3-8M10 20a2 2 0 0 0 4 0" />
        </svg>
      </button>
      <button
        type="button"
        class:on={panel === "recordings"}
        onclick={() => (panel = panel === "recordings" ? null : "recordings")}
        aria-label="Recordings"
      >
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <rect x="3" y="5" width="18" height="14" rx="2" />
          <path d="M10 9.5v5l4-2.5z" />
        </svg>
      </button>
      <button
        type="button"
        class:on={panel === "settings"}
        onclick={() => (panel = panel === "settings" ? null : "settings")}
        aria-label="Settings"
      >
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <path d="M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12M20 18h0" />
          <circle cx="16" cy="6" r="2" />
          <circle cx="10" cy="12" r="2" />
          <circle cx="18" cy="18" r="2" />
        </svg>
      </button>
      <button
        type="button"
        class:on={panel === "presets"}
        onclick={() => (panel = panel === "presets" ? null : "presets")}
        aria-label="Presets and patrol"
      >
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <circle cx="12" cy="12" r="8" />
          <circle cx="12" cy="12" r="3" />
          <path d="M12 2v3M12 19v3M2 12h3M19 12h3" />
        </svg>
      </button>
      <button type="button" onclick={fullscreen} title="Fullscreen (f)" aria-label="Fullscreen">
        <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5" /></svg>
      </button>
    </nav>

    {#if !pb}
      <button
        type="button"
        class="ptt"
        class:on={talking}
        aria-label="Hold to talk (Space)"
        onpointerdown={talkStart}
        onpointerup={talkStop}
        onpointercancel={talkStop}
        onpointerleave={talkStop}
        oncontextmenu={(e) => e.preventDefault()}
      >
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <rect x="9" y="3" width="6" height="11" rx="3" />
          <path d="M5 11a7 7 0 0 0 14 0M12 18v3" />
        </svg>
        <span>{talking ? "Talking" : "Hold"}</span>
      </button>
    {/if}

    {#if pb}
      <div class="pbbar">
        <button type="button" onclick={() => jump(-30)} aria-label="Back 30 seconds">−30s</button>
        <button type="button" class="big" onclick={togglePause} aria-label={pb.paused ? "Play" : "Pause"}>
          {pb.paused ? "▶" : "❚❚"}
        </button>
        <button type="button" onclick={() => jump(30)} aria-label="Forward 30 seconds">+30s</button>
        {#each [1, 2, 4, 8] as sp (sp)}
          <button type="button" class:on={pb.speed === sp} onclick={() => pb && play(Math.floor(pb.pos), pb.end, sp)}>
            {sp}×
          </button>
        {/each}
        <button type="button" class="live-btn" onclick={backToLive}>Live</button>
      </div>
    {/if}

    {#if toast}
      <div class="toast" role="alert">{toast}</div>
    {/if}
  </section>

  {#if panel}
    <aside class="panel">
      <header>
        <h2>
          {{ settings: "Camera settings", events: "Events", recordings: "Recordings", presets: "Presets & patrol" }[
            panel
          ]}
        </h2>
        <button type="button" class="close" onclick={() => (panel = null)} aria-label="Close">✕</button>
      </header>
      <div class="scroll">
        {#if panel === "settings"}
          <SettingsPanel onerror={error} />
        {:else if panel === "presets"}
          <PresetsPanel onerror={error} />
        {:else if panel === "recordings"}
          <RecordingsPanel {hevc} onplay={play} onerror={error} />
        {:else}
          <EventsPanel live={liveEvents} />
        {/if}
      </div>
    </aside>
  {/if}
</main>
