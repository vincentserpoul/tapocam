export type Quality = "sd" | "hd";
export type Stats = { width: number; height: number; fps: number; kbps: number; bufferMs: number; codec: string };
type Listener = { state(s: string): void; stats(s: Stats): void };

/** True when this browser can receive H.265 over WebRTC (needed for 4K). */
export function canHevc(): boolean {
  const caps = globalThis.RTCRtpReceiver?.getCapabilities?.("video");
  return !!caps?.codecs.some((c) => c.mimeType.toLowerCase() === "video/h265");
}

/** Waits for ICE gathering; host candidates only, so this is quick. */
function gathered(pc: RTCPeerConnection): Promise<void> {
  if (pc.iceGatheringState === "complete") return Promise.resolve();
  return new Promise((res) => {
    const done = () => pc.iceGatheringState === "complete" && res();
    pc.addEventListener("icegatheringstatechange", done);
    setTimeout(res, 1500);
  });
}

/**
 * One WebRTC session to the hub (WHEP-style: POST offer, get answer).
 * Video is the camera's own H.264/H.265, audio its G.711 (PCMA).
 */
export class Player {
  private pc?: RTCPeerConnection;
  private statsTimer?: ReturnType<typeof setInterval>;
  private retry?: ReturnType<typeof setTimeout>;
  private last = { bytes: 0, t: 0 };
  private closed = false;
  /** Upstream audio slot for push-to-talk. */
  talk?: RTCRtpSender;

  constructor(
    private video: HTMLVideoElement,
    private on: Listener,
  ) {}

  async start(quality: Quality) {
    this.stop();
    this.closed = false;
    this.on.state("connecting");
    const pc = new RTCPeerConnection({ bundlePolicy: "max-bundle" });
    this.pc = pc;
    const v = pc.addTransceiver("video", { direction: "recvonly" });
    const a = pc.addTransceiver("audio", { direction: "sendrecv" });
    this.talk = a.sender;
    const want = quality === "hd" ? "video/h265" : "video/h264";
    const codecs = RTCRtpReceiver.getCapabilities("video")?.codecs.filter((c) => c.mimeType.toLowerCase() === want);
    if (codecs?.length) v.setCodecPreferences(codecs);
    const pcma = RTCRtpReceiver.getCapabilities("audio")?.codecs.filter(
      (c) => c.mimeType.toLowerCase() === "audio/pcma",
    );
    if (pcma?.length) a.setCodecPreferences(pcma);

    pc.ontrack = (e) => {
      // Play as soon as frames decode: no extra buffering.
      const r = e.receiver as RTCRtpReceiver & { jitterBufferTarget?: number | null; playoutDelayHint?: number };
      r.jitterBufferTarget = 0; // standard
      r.playoutDelayHint = 0; // older Chromium
      const ms = (this.video.srcObject as MediaStream | null) ?? new MediaStream();
      ms.addTrack(e.track);
      this.video.srcObject = ms;
      this.video.play().catch(() => {});
    };
    pc.onconnectionstatechange = () => {
      this.on.state(pc.connectionState);
      if (pc.connectionState === "failed" || pc.connectionState === "disconnected") this.reconnect(quality);
    };

    try {
      await pc.setLocalDescription(await pc.createOffer());
      await gathered(pc);
      const r = await fetch(`/api/webrtc?quality=${quality}`, {
        method: "POST",
        headers: { "content-type": "application/sdp" },
        body: pc.localDescription?.sdp,
      });
      if (!r.ok) throw new Error(await r.text());
      await pc.setRemoteDescription({ type: "answer", sdp: await r.text() });
    } catch (e) {
      this.on.state(`error: ${(e as Error).message}`);
      this.reconnect(quality);
      return;
    }
    this.statsTimer = setInterval(() => this.poll(), 1000);
  }

  private reconnect(q: Quality) {
    if (this.closed || this.retry) return;
    this.retry = setTimeout(() => {
      this.retry = undefined;
      this.start(q);
    }, 2000);
  }

  private async poll() {
    const pc = this.pc;
    if (!pc) return;
    const report = await pc.getStats();
    let s: Stats | undefined;
    const codecs = new Map<string, string>();
    report.forEach((r) => {
      if (r.type === "codec") codecs.set(r.id, r.mimeType);
    });
    report.forEach((r) => {
      if (r.type !== "inbound-rtp" || r.kind !== "video") return;
      const dt = (r.timestamp - this.last.t) / 1000;
      const kbps = this.last.t && dt > 0 ? ((r.bytesReceived - this.last.bytes) * 8) / 1000 / dt : 0;
      this.last = { bytes: r.bytesReceived, t: r.timestamp };
      s = {
        width: r.frameWidth ?? 0,
        height: r.frameHeight ?? 0,
        fps: Math.round(r.framesPerSecond ?? 0),
        kbps: Math.round(kbps),
        bufferMs: r.jitterBufferEmittedCount
          ? Math.round((r.jitterBufferDelay / r.jitterBufferEmittedCount) * 1000)
          : 0,
        codec: (codecs.get(r.codecId) ?? "").replace("video/", ""),
      };
    });
    if (s) this.on.stats(s);
  }

  stop() {
    this.closed = true;
    clearInterval(this.statsTimer);
    clearTimeout(this.retry);
    this.retry = undefined;
    this.pc?.close();
    this.pc = undefined;
    this.talk = undefined;
    this.video.srcObject = null;
    this.last = { bytes: 0, t: 0 };
  }
}
