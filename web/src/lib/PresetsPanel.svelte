<script lang="ts">
import { call1, pick } from "./api";

let { onerror }: { onerror: (m: string) => void } = $props();
type Preset = { id: string; name: string };
let presets = $state<Preset[]>([]);
let name = $state("");
let busy = $state(false);
let patrol = $state<"x" | "y" | null>(null);

async function run(label: string, f: () => Promise<unknown>) {
  busy = true;
  try {
    await f();
  } catch (e) {
    onerror(`${label}: ${(e as Error).message}`);
  } finally {
    busy = false;
  }
}

async function load() {
  await run("Presets", async () => {
    const r = await call1("getPresetConfig", { preset: { name: ["preset"] } });
    const ids = (pick(r, "preset.preset.id") as string[] | undefined) ?? [];
    const names = (pick(r, "preset.preset.name") as string[] | undefined) ?? [];
    presets = ids.map((id, i) => ({ id, name: names[i] ?? id }));
  });
}

const go = (p: Preset) => run(p.name, () => call1("motorMoveToPreset", { preset: { goto_preset: { id: p.id } } }));

async function save() {
  const n = name.trim();
  if (!n) return;
  await run("Save preset", () => call1("addMotorPostion", { preset: { set_preset: { name: n, save_ptz: "1" } } }));
  name = "";
  await load();
}

async function remove(p: Preset) {
  if (!confirm(`Delete preset “${p.name}”?`)) return;
  await run("Delete preset", () => call1("deletePreset", { preset: { remove_preset: { id: [p.id] } } }));
  await load();
}

async function sweep(coord: "x" | "y") {
  await run("Patrol", () => call1("cruiseMove", { motor: { cruise: { coord } } }));
  patrol = coord;
}

async function stop() {
  await run("Patrol", () => call1("cruiseStop", { motor: { cruise_stop: {} } }));
  patrol = null;
}

async function calibrate() {
  if (!confirm("Calibrate: the camera sweeps its whole range, then returns. Continue?")) return;
  await run("Calibrate", () => call1("manualCalibrate", { motor: { manual_cali: "" } }));
}

$effect(() => {
  load();
});
</script>

<h3>Presets</h3>
{#each presets as p (p.id)}
  <div class="row">
    <button type="button" class="go" disabled={busy} onclick={() => go(p)}>{p.name}</button>
    <button type="button" class="del" disabled={busy} onclick={() => remove(p)} aria-label={`Delete ${p.name}`}>
      ✕
    </button>
  </div>
{:else}
  <p class="note">No presets yet: aim the camera, name the position and save it.</p>
{/each}
<form
  class="row"
  onsubmit={(e) => {
    e.preventDefault();
    save();
  }}
>
  <input bind:value={name} maxlength="16" placeholder="Name this position" aria-label="Preset name">
  <button type="submit" class="action" disabled={busy || !name.trim()}>Save</button>
</form>

<h3>Patrol</h3>
<div class="row buttons">
  <button type="button" class:on={patrol === "x"} disabled={busy} onclick={() => sweep("x")}>Sweep ↔</button>
  <button type="button" class:on={patrol === "y"} disabled={busy} onclick={() => sweep("y")}>Sweep ↕</button>
  <button type="button" disabled={busy} onclick={stop}>Stop</button>
</div>

<h3>Motor</h3>
<div class="row buttons">
  <button type="button" disabled={busy} onclick={calibrate}>Calibrate</button>
</div>

<style>
h3 {
  margin: 18px 12px 6px;
  font-size: 12px;
  text-transform: uppercase;
  letter-spacing: 0.08em;
  color: var(--muted);
}
.row {
  display: flex;
  align-items: center;
  gap: 8px;
  min-height: 48px;
  padding: 0 12px;
}
.buttons {
  flex-wrap: wrap;
}
button,
input {
  border: 0;
  border-radius: 999px;
  padding: 8px 14px;
  background: var(--hover);
  color: var(--fg);
  font: inherit;
}
.go {
  flex: 1;
  text-align: left;
  border-radius: 12px;
}
input {
  flex: 1;
  min-width: 0;
  border-radius: 12px;
}
.action,
button.on {
  background: var(--accent);
  color: #000;
  font-weight: 600;
}
.del {
  background: transparent;
  color: var(--muted);
}
button:disabled {
  opacity: 0.5;
}
.note {
  margin: 4px 12px;
  color: var(--muted);
  font-size: 13px;
}
</style>
