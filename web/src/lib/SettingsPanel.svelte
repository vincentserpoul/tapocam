<script lang="ts">
import { camera, pick, testNotification } from "./api";
import { SETTINGS, type Setting } from "./settings";

let { onerror }: { onerror: (m: string) => void } = $props();
let ntfy = $state<"idle" | "sending" | "sent">("idle");

async function testNtfy() {
  ntfy = "sending";
  try {
    await testNotification();
    ntfy = "sent";
  } catch (e) {
    ntfy = "idle";
    onerror(`Notification: ${(e as Error).message}`);
  }
}
let values = $state<Record<string, string | undefined>>({});
let pending = $state<Record<string, boolean>>({});
const groups = [...new Set(SETTINGS.map((s) => s.group))];

async function load() {
  // One round-trip for every setting; settings sharing a read share the call.
  const keys = [...new Set(SETTINGS.map((s) => JSON.stringify(s.get)))];
  const res = await camera(keys.map((k) => JSON.parse(k))).catch((e) => {
    onerror(e.message);
    return [];
  });
  for (const s of SETTINGS) {
    const raw = pick(res[keys.indexOf(JSON.stringify(s.get))]?.result, s.path);
    values[s.id] = s.read ? s.read(raw) : typeof raw === "string" ? raw : undefined;
  }
}

async function change(s: Setting, v: string) {
  const prev = values[s.id];
  values[s.id] = v;
  pending[s.id] = true;
  try {
    const [r] = await camera([s.set(v)]);
    if (r?.error) throw new Error(r.error);
  } catch (e) {
    values[s.id] = prev;
    onerror(`${s.label}: ${(e as Error).message}`);
  } finally {
    pending[s.id] = false;
  }
}

$effect(() => {
  load();
});
</script>

{#each groups as g (g)}
  <h3>{g}</h3>
  {#each SETTINGS.filter((s) => s.group === g) as s (s.id)}
    {@const v = values[s.id]}
    <div class="row" class:pending={pending[s.id]} class:na={v === undefined}>
      <label for={`set-${s.id}`}>{s.label}</label>
      {#if s.range}
        <input
          id={`set-${s.id}`}
          type="range"
          min={s.range[0]}
          max={s.range[1]}
          value={v ?? 0}
          disabled={v === undefined}
          onchange={(e) => change(s, e.currentTarget.value)}
        >
      {:else if s.options}
        <select
          id={`set-${s.id}`}
          value={v}
          disabled={v === undefined}
          onchange={(e) => change(s, e.currentTarget.value)}
        >
          {#each s.options as [val, text] (val)}
            <option value={val}>{text}</option>
          {/each}
        </select>
      {:else}
        <input
          id={`set-${s.id}`}
          type="checkbox"
          role="switch"
          aria-checked={v === "on"}
          checked={v === "on"}
          disabled={v === undefined}
          onchange={(e) => change(s, e.currentTarget.checked ? "on" : "off")}
        >
      {/if}
    </div>
  {/each}
{/each}

<h3>Notifications</h3>
<div class="row">
  <span>Phone notifications (ntfy)</span>
  <button type="button" class="action" disabled={ntfy === "sending"} onclick={testNtfy}>
    {ntfy === "sent" ? "Sent ✓" : ntfy === "sending" ? "Sending…" : "Send test"}
  </button>
</div>

<style>
h3 {
  margin: 18px 4px 6px;
  font-size: 12px;
  text-transform: uppercase;
  letter-spacing: 0.08em;
  color: var(--muted);
}
.row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  min-height: 48px;
  padding: 0 12px;
  border-radius: 12px;
  gap: 12px;
}
.row:hover {
  background: var(--hover);
}
.action {
  border: 0;
  border-radius: 999px;
  padding: 8px 14px;
  background: var(--accent);
  color: #000;
  font-weight: 600;
}
.action:disabled {
  opacity: 0.6;
}
.pending {
  opacity: 0.6;
}
.na {
  opacity: 0.4;
}
select {
  background: var(--panel-2);
  color: var(--fg);
  border: 1px solid var(--line);
  border-radius: 8px;
  padding: 6px 8px;
}
</style>
