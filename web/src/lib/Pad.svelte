<script lang="ts">
import { ptzMove } from "./api";

let { step = 8, onerror }: { step?: number; onerror: (m: string) => void } = $props();
let timer: ReturnType<typeof setInterval> | undefined;
let busy = false;

async function nudge(dx: number, dy: number) {
  if (busy) return;
  busy = true;
  try {
    await ptzMove(dx * step, dy * step);
  } catch (e) {
    onerror((e as Error).message);
    release();
  } finally {
    busy = false;
  }
}

function press(e: PointerEvent, dx: number, dy: number) {
  (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
  release();
  nudge(dx, dy);
  timer = setInterval(() => nudge(dx, dy), 350);
}

function release() {
  clearInterval(timer);
  timer = undefined;
}

const dirs: [string, number, number, string][] = [
  ["up", 0, 1, "M12 6l-6 7h12z"],
  ["left", -1, 0, "M6 12l7-6v12z"],
  ["right", 1, 0, "M18 12l-7-6v12z"],
  ["down", 0, -1, "M12 18l-6-7h12z"],
];
</script>

<fieldset class="pad" aria-label="Pan and tilt">
  {#each dirs as [name, dx, dy, d] (name)}
    <button
      type="button"
      class={name}
      aria-label={`Pan ${name}`}
      onpointerdown={(e) => press(e, dx, dy)}
      onpointerup={release}
      onpointercancel={release}
      onlostpointercapture={release}
    >
      <svg viewBox="0 0 24 24" aria-hidden="true"><path {d} /></svg>
    </button>
  {/each}
</fieldset>

<style>
.pad {
  position: relative;
  width: 156px;
  height: 156px;
  border-radius: 50%;
  background: var(--glass);
  backdrop-filter: blur(12px);
  touch-action: none;
}
button {
  position: absolute;
  width: 56px;
  height: 56px;
  border: 0;
  border-radius: 50%;
  background: transparent;
  color: var(--fg);
  display: grid;
  place-items: center;
}
button:active {
  background: var(--accent-soft);
}
svg {
  width: 28px;
  fill: currentColor;
}
.up {
  top: 4px;
  left: 50px;
}
.down {
  bottom: 4px;
  left: 50px;
}
.left {
  left: 4px;
  top: 50px;
}
.right {
  right: 4px;
  top: 50px;
}
</style>
