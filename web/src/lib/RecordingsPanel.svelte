<script lang="ts">
import { camera, pick } from "./api";

type Segment = { start: number; end: number };
let {
  hevc,
  onplay,
  onerror,
}: { hevc: boolean; onplay: (start: number, end: number) => void; onerror: (m: string) => void } = $props();

let days = $state<string[]>([]);
let day = $state<string | null>(null);
let segments = $state<Segment[]>([]);
let marks = $state<number[]>([]);
let loading = $state(false);
type Card = { status: string; free: string; total: string; percentUsed: number };
let card = $state<Card | null>(null);

async function loadCard() {
  const [r] = await camera([{ method: "getSdCardStatus", params: { harddisk_manage: { table: ["hd_info"] } } }]).catch(
    () => [],
  );
  const info = (pick(r?.result, "harddisk_manage.hd_info.0.hd_info_1") ?? null) as Record<string, string> | null;
  if (!info) return;
  const free = Number(info.video_free_space_accurate ?? 0);
  const total = Number(info.video_total_space_accurate ?? 0);
  card = {
    status: info.status ?? "unknown",
    free: info.video_free_space ?? info.free_space ?? "?",
    total: info.video_total_space ?? info.total_space ?? "?",
    percentUsed: total > 0 ? Math.round(((total - free) / total) * 100) : 0,
  };
}

const ymd = (d: Date) =>
  `${d.getFullYear()}${String(d.getMonth() + 1).padStart(2, "0")}${String(d.getDate()).padStart(2, "0")}`;
const dayStart = (s: string) => new Date(+s.slice(0, 4), +s.slice(4, 6) - 1, +s.slice(6, 8)).getTime() / 1000;
const label = (s: string) =>
  new Date(dayStart(s) * 1000).toLocaleDateString(undefined, { weekday: "short", day: "numeric", month: "short" });
const hm = (t: number) => new Date(t * 1000).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
const dur = (s: Segment) => {
  const m = Math.round((s.end - s.start) / 60);
  return m < 60 ? `${m} min` : `${Math.floor(m / 60)} h ${m % 60} min`;
};

async function loadDays() {
  const now = new Date();
  const from = new Date(now.getFullYear() - 1, now.getMonth(), now.getDate());
  const [r] = await camera([
    {
      method: "searchDateWithVideo",
      params: { playback: { search_year_utility: { channel: [0], start_date: ymd(from), end_date: ymd(now) } } },
    },
  ]).catch((e) => {
    onerror(e.message);
    return [];
  });
  const list = (pick(r?.result, "playback.search_results") as Record<string, { date: string }>[] | undefined) ?? [];
  days = list.flatMap((o) => Object.values(o).map((v) => v.date)).sort((a, b) => b.localeCompare(a));
  if (days[0]) select(days[0]);
}

async function select(d: string) {
  day = d;
  loading = true;
  const s0 = dayStart(d);
  const res = await camera([
    {
      method: "searchVideoOfDay",
      params: { playback: { search_video_utility: { channel: 0, date: d, start_index: 0, end_index: 999, id: 1 } } },
    },
    {
      method: "searchDetectionList",
      params: {
        playback: {
          search_detection_list: { channel: 0, start_time: s0, end_time: s0 + 86400, start_index: 0, end_index: 999 },
        },
      },
    },
  ]).catch((e) => {
    onerror(e.message);
    return [];
  });
  loading = false;
  const vids =
    (pick(res[0]?.result, "playback.search_video_results") as Record<string, Record<string, number>>[]) ?? [];
  // The camera writes one-minute files: join back-to-back ones into clips.
  const sorted = vids
    .flatMap((o) => Object.values(o).map((v) => ({ start: v.startTime, end: v.endTime })))
    .sort((a, b) => a.start - b.start);
  const merged: Segment[] = [];
  for (const v of sorted) {
    const last = merged.at(-1);
    if (last && v.start - last.end <= 3) last.end = Math.max(last.end, v.end);
    else merged.push({ ...v });
  }
  segments = merged.reverse();
  const dets = (pick(res[1]?.result, "playback.search_detection_list") as { start_time: number }[]) ?? [];
  marks = dets.map((d) => d.start_time);
}

/** Tap on the 24 h bar: play the segment under the finger from that point. */
function seek(e: MouseEvent) {
  if (!day) return;
  const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
  const t = dayStart(day) + Math.floor(((e.clientX - r.left) / r.width) * 86400);
  const seg = segments.find((s) => t >= s.start && t < s.end) ?? segments.find((s) => s.start >= t);
  if (seg) onplay(Math.max(t, seg.start), seg.end);
}

const pct = (t: number) => (day ? ((t - dayStart(day)) / 86400) * 100 : 0);

$effect(() => {
  loadDays();
  loadCard();
});
</script>

{#if card}
  <div class="card" class:bad={card.status !== "normal"}>
    <span>SD card {card.status === "normal" ? "" : `· ${card.status}`}</span>
    <span class="muted small">{card.free} free of {card.total}</span>
    <div class="bar" aria-hidden="true"><div style:width={`${card.percentUsed}%`}></div></div>
  </div>
{/if}

{#if !hevc}
  <p class="warn">
    Recordings are 4K HEVC and this browser can't decode HEVC in real time. Use the download buttons and open the file
    in VLC, or play from a phone or a Chrome/Edge/Safari with hardware HEVC.
  </p>
{/if}

<div class="days">
  {#each days as d (d)}
    <button type="button" class:on={d === day} onclick={() => select(d)}>{label(d)}</button>
  {/each}
</div>

{#if day}
  <button type="button" class="bar" onclick={seek} aria-label="Timeline: tap to play from that time">
    {#each segments as s (s.start)}
      <span class="seg" style:left="{pct(s.start)}%" style:width="{Math.max(0.3, pct(s.end) - pct(s.start))}%"></span>
    {/each}
    {#each marks as m (m)}
      <span class="mark" style:left="{pct(m)}%"></span>
    {/each}
  </button>
  <div class="hours"><span>00</span><span>06</span><span>12</span><span>18</span><span>24</span></div>
{/if}

{#if loading}
  <p class="muted">Loading…</p>
{/if}
<ul>
  {#each segments as s (s.start)}
    <li>
      <button type="button" class="play" disabled={!hevc} onclick={() => onplay(s.start, s.end)}>
        <span>{hm(s.start)} – {hm(s.end)}</span>
        <span class="muted">{dur(s)}</span>
      </button>
      <a class="dl" href="/api/recordings/download?start={s.start}&end={s.end}" download aria-label="Download">⤓</a>
    </li>
  {/each}
</ul>
<p class="muted small">
  The camera overwrites the oldest footage when the card is full. Deleting single clips isn't exposed by the camera's
  local API.
</p>

<style>
.warn {
  background: #3a2a10;
  border: 1px solid #ffb34766;
  border-radius: 12px;
  padding: 10px 12px;
  font-size: 13px;
}
.days {
  display: flex;
  gap: 6px;
  overflow-x: auto;
  padding: 8px 0;
}
.days button {
  flex: none;
  border: 1px solid var(--line);
  background: transparent;
  color: var(--fg);
  border-radius: 999px;
  padding: 6px 12px;
  font-size: 13px;
}
.days .on {
  background: var(--accent);
  color: #001018;
  border-color: var(--accent);
}
.bar {
  position: relative;
  display: block;
  width: 100%;
  height: 44px;
  margin-top: 8px;
  border: 0;
  border-radius: 8px;
  background: var(--panel-2);
  padding: 0;
}
.seg {
  position: absolute;
  top: 10px;
  bottom: 10px;
  background: var(--accent);
  border-radius: 2px;
}
.mark {
  position: absolute;
  top: 4px;
  width: 2px;
  height: 8px;
  background: var(--danger);
}
.hours {
  display: flex;
  justify-content: space-between;
  font-size: 11px;
  color: var(--muted);
  padding: 2px 2px 8px;
}
ul {
  list-style: none;
  padding: 0;
  margin: 0;
}
li {
  display: flex;
  align-items: center;
  border-bottom: 1px solid var(--line);
}
.play {
  flex: 1;
  display: flex;
  justify-content: space-between;
  border: 0;
  background: transparent;
  color: var(--fg);
  padding: 12px 8px;
  text-align: left;
}
.play:disabled {
  cursor: default;
}
.dl {
  width: 44px;
  height: 44px;
  display: grid;
  place-items: center;
  color: var(--accent);
  text-decoration: none;
  font-size: 20px;
}
.card {
  display: grid;
  grid-template-columns: 1fr auto;
  gap: 6px 12px;
  align-items: center;
  margin: 4px 12px 12px;
}
.card.bad span:first-child {
  color: var(--danger);
}
.card .bar {
  grid-column: 1 / -1;
  height: 6px;
  border-radius: 3px;
  background: var(--hover);
  overflow: hidden;
}
.card .bar div {
  height: 100%;
  background: var(--accent);
}
.muted {
  color: var(--muted);
}
.small {
  font-size: 12px;
}
</style>
