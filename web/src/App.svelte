<script lang="ts">
import { type CamEvent, ptzMove, siren } from "./lib/api";
import EventsPanel from "./lib/EventsPanel.svelte";
import { kindLabel } from "./lib/kinds";
import Pad from "./lib/Pad.svelte";
import { canHevc, Player, type Quality, type Stats } from "./lib/player";
import SettingsPanel from "./lib/SettingsPanel.svelte";

type Panel = "settings" | "events" | null;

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
let sirenOn = $state(false);
let hideTimer: ReturnType<typeof setTimeout>;

// Field of view used to turn screen distances into pan/tilt units.
const FOV_X = 90;
const FOV_Y = 50;

function connect() {
  player?.start(quality === "hd" && hevc ? "hd" : "sd");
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

async function toggleSiren() {
  if (!sirenOn && !confirm("Sound the camera siren?")) return;
  try {
    await siren(!sirenOn);
    sirenOn = !sirenOn;
  } catch (e) {
    error((e as Error).message);
  }
}

// Drag the picture to pan; double-tap to centre on a point.
let drag: { x: number; y: number } | null = null;
function down(e: PointerEvent) {
  drag = { x: e.clientX, y: e.clientY };
}
function up(e: PointerEvent) {
  poke();
  if (!drag) return;
  const r = video.getBoundingClientRect();
  const dx = e.clientX - drag.x;
  const dy = e.clientY - drag.y;
  drag = null;
  if (Math.hypot(dx, dy) < 24) return;
  ptzMove((-dx / r.width) * FOV_X, (dy / r.height) * FOV_Y).catch((err) => error(err.message));
}
function dbl(e: MouseEvent) {
  const r = video.getBoundingClientRect();
  const px = (e.clientX - r.left) / r.width - 0.5;
  const py = (e.clientY - r.top) / r.height - 0.5;
  ptzMove(px * FOV_X, -py * FOV_Y).catch((err) => error(err.message));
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
  } else if (e.key === "f") fullscreen();
  else if (e.key === "m") toggleMute();
  else if (e.key === "h" && hevc) setQuality(quality === "hd" ? "sd" : "hd");
  else if (e.key === "s") {
    showStats = !showStats;
    localStorage.setItem("stats", showStats ? "1" : "0");
  } else if (e.key === "Escape") panel = null;
}

const live = $derived(conn === "connected");
</script>

<svelte:window onkeydown={key} onmousemove={poke} />

<main class:docked={panel !== null}>
  <section class="stage" class:hide={!controls && panel === null}>
    <!-- svelte-ignore a11y_media_has_caption -->
    <video
      bind:this={video}
      autoplay
      playsinline
      {muted}
      disablepictureinpicture
      onpointerdown={down}
      onpointerup={up}
      ondblclick={dbl}
    ></video>

    {#if !live}
      <div class="status">{conn === "connecting" || conn === "new" ? "Connecting…" : conn}</div>
    {/if}

    <header class="top">
      <span class="pill" class:live>{live ? "LIVE" : "…"}</span>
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

    <div class="pad-slot"><Pad onerror={error} /></div>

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
      <button type="button" class:danger={sirenOn} onclick={toggleSiren} aria-label="Siren">
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <path d="M7 18v-6a5 5 0 0 1 10 0v6M5 21h14M12 3v2M4.2 6.2l1.4 1.4M19.8 6.2l-1.4 1.4" />
        </svg>
      </button>
      <button type="button" onclick={fullscreen} title="Fullscreen (f)" aria-label="Fullscreen">
        <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5" /></svg>
      </button>
    </nav>

    {#if toast}
      <div class="toast" role="alert">{toast}</div>
    {/if}
  </section>

  {#if panel}
    <aside class="panel">
      <header>
        <h2>{panel === "settings" ? "Camera settings" : "Events"}</h2>
        <button type="button" class="close" onclick={() => (panel = null)} aria-label="Close">✕</button>
      </header>
      <div class="scroll">
        {#if panel === "settings"}
          <SettingsPanel onerror={error} />
        {:else}
          <EventsPanel live={liveEvents} />
        {/if}
      </div>
    </aside>
  {/if}
</main>
