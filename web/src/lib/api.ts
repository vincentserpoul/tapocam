export type Call = { method: string; params?: unknown };
export type CallResult = { result?: Record<string, unknown>; error?: string };

async function post<T>(path: string, body: unknown): Promise<T> {
  const r = await fetch(path, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
  });
  const data = await r.json();
  if (!r.ok) throw new Error(data.error ?? r.statusText);
  return data as T;
}

/** Batched control-API calls; one round-trip for many settings. */
export const camera = (calls: Call[]) => post<CallResult[]>("/api/camera", calls);

export async function call1(method: string, params: unknown = {}): Promise<Record<string, unknown>> {
  const [r] = await camera([{ method, params }]);
  if (!r || r.error) throw new Error(r?.error ?? "no response");
  return r.result ?? {};
}

export const ptzMove = (x: number, y: number) =>
  call1("motorMove", { motor: { move: { x_coord: String(Math.round(x)), y_coord: String(Math.round(y)) } } });

export const siren = (on: boolean) => post("/api/siren", { on });

export type CamEvent = { id: number; kind: string; start: number; end?: number | null };
export const events = async (): Promise<CamEvent[]> => (await fetch("/api/events")).json();

/** Reads a dotted path such as `lens_mask.lens_mask_info.enabled`. */
export function pick(obj: unknown, path: string): unknown {
  return path.split(".").reduce<unknown>((o, k) => (o as Record<string, unknown> | undefined)?.[k], obj);
}

/** Asks the hub to send a test notification; throws ntfy's answer on failure. */
export async function testNotification(): Promise<void> {
  const r = await fetch("/api/notify/test", { method: "POST" });
  if (!r.ok) throw new Error((await r.json().catch(() => ({}))).error ?? r.statusText);
}
