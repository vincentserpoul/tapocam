<script lang="ts">
import { type CamEvent, events as fetchEvents } from "./api";
import { kindLabel } from "./kinds";

let { live }: { live: CamEvent[] } = $props();
let history = $state<CamEvent[]>([]);
let filter = $state("all");

$effect(() => {
  fetchEvents().then((e) => (history = e));
});

// Live updates replace the stored copy of the same event.
const all = $derived.by(() => {
  const byId = new Map(history.map((e) => [e.id, e]));
  for (const e of live) byId.set(e.id, e);
  return [...byId.values()].sort((a, b) => b.start - a.start);
});
const kinds = $derived(["all", ...new Set(all.map((e) => e.kind))]);
const shown = $derived(all.filter((e) => filter === "all" || e.kind === filter).slice(0, 300));

const fmt = new Intl.DateTimeFormat(undefined, {
  weekday: "short",
  hour: "2-digit",
  minute: "2-digit",
  second: "2-digit",
});
const dur = (e: CamEvent) => (e.end ? `${Math.max(1, e.end - e.start)} s` : "now");
</script>

<div class="chips">
  {#each kinds as k (k)}
    <button type="button" class:on={filter === k} onclick={() => (filter = k)}>
      {k === "all" ? "All" : kindLabel(k).text}
    </button>
  {/each}
</div>
{#if shown.length === 0}
  <p class="empty">No events yet. Detections appear here and are pushed to ntfy.</p>
{/if}
<ul>
  {#each shown as e (e.id)}
    <li class:active={!e.end}>
      <span class="ico">{kindLabel(e.kind).icon}</span>
      <span class="what">{kindLabel(e.kind).text}</span>
      <span class="when">{fmt.format(new Date(e.start * 1000))}</span>
      <span class="dur">{dur(e)}</span>
    </li>
  {/each}
</ul>

<style>
.chips {
  display: flex;
  gap: 6px;
  flex-wrap: wrap;
  margin: 8px 0 12px;
}
.chips button {
  border: 1px solid var(--line);
  background: transparent;
  color: var(--fg);
  border-radius: 999px;
  padding: 6px 12px;
  font-size: 13px;
}
.chips .on {
  background: var(--accent);
  border-color: var(--accent);
  color: #001018;
}
ul {
  list-style: none;
  margin: 0;
  padding: 0;
}
li {
  display: grid;
  grid-template-columns: 28px 1fr auto;
  grid-template-rows: auto auto;
  column-gap: 10px;
  padding: 10px 8px;
  border-bottom: 1px solid var(--line);
}
.ico {
  grid-row: span 2;
  font-size: 20px;
  align-self: center;
}
.when,
.dur {
  color: var(--muted);
  font-size: 12px;
}
.dur {
  text-align: right;
}
.active .dur {
  color: var(--danger);
  font-weight: 600;
}
.empty {
  color: var(--muted);
}
</style>
