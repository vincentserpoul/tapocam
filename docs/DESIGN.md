# tapocam: design

A self-hosted hub plus a PWA for a TP-Link Tapo C260, built for low latency and
good controls on a desktop and on an Android phone in landscape.

## Architecture

```
 Android / desktop browser (PWA, Svelte 5)
        │  HTTPS (Caddy, Authelia forward-auth)        WebRTC media: 1 UDP port
        ▼                                               ▼
 tapocam hub (Rust, podman quadlet, Network=host, vsm-homelab)
   ├─ control API client (crate `tapo`): HTTPS :443, secure login, securePassthrough
   ├─ live: RTSP :554 (retina) ──► WebRTC (str0m), packets passed through, never transcoded
   ├─ events: ONVIF :2020 PullPoint + detection config ──► ntfy (topic `tapocam`)
   ├─ SD card: list, delete and download through the control API, playback over :8800
   └─ talk-back: browser mic (Opus) ──► G.711 A-law ──► camera speaker (:8800)
        │
        ▼
 Tapo C260 192.168.50.240 (no internet: blocked at the router)
```

Remote access: Tailscale. vsm-homelab advertises its own /32, and split DNS
serves `home.<domain>`. The hub binds HTTP to 127.0.0.1; Caddy terminates
TLS at `cam.home.<domain>`, and the hub signs users in with OIDC (Authelia).
The WebRTC UDP port is opened to the
trusted LAN in nftables. `tailscale0` is already accepted.

## Camera facts (probed 2026-12-13)

| Item | Value |
|---|---|
| Model / firmware | C260 1.0, 1.3.2 Build 260902 (EU) |
| Control login | `encrypt_type` 3, user `admin`, SHA-256 of the password. Locked out after 10 failed attempts |
| stream1 | HEVC Main 3840×2160 ~25 fps + G.711 A-law 8 kHz mono |
| stream2 | H.264 High 1280×720 ~25 fps + G.711 A-law 8 kHz mono |
| SD | 227 GB |
| Detections | motion, person, pet, vehicle, baby cry, meow, bark, glass break, line crossing, tamper |
| Other | PTZ, patrol, target tracking, privacy mask, alarm, day/night, OSD, LED, image style, rotation |

Login safety: `Client::login` checks the camera's `device_confirm` before
sending the password digest. A wrong password is therefore detected
**without spending an attempt**. A rejected login is never retried
automatically.

## Video policy

Start on stream2 (H.264 720p) for an instant first frame and the lowest
latency. An **HD** toggle switches to stream1 (HEVC 4K) when the browser offers
H.265 in its WebRTC SDP (Chrome or Android with a hardware decoder, Safari).
The hub keeps one RTSP session per stream however many viewers there are, and
fans the packets out.

## Protocol notes (verified on the C260, fw 1.3.2)

- **Control API:** `encrypt_type` 3. Session key `lsk`/`ivb` = SHA-256(label + cnonce + nonce + SHA-256(cnonce + hashedPw + nonce))[:16]. The `Tapo_tag` header binds the exact body and `Seq`.
- **Unsupported or unknown here:** `setClockStatus`, `setAudioConfig`, `moveMotorStep`/`relativeMove`, and any per-clip SD delete method. Use `setSpeakerVolume`, `setMicrophoneVolume`, `getAlertConfig`/`setAlertConfig`, and ONVIF `SetSystemDateAndTime`.
- **ONVIF events:** topics `CellMotionDetector/Motion` (IsMotion), `PeopleDetector/People` (IsPeople), `TamperDetector`, `LineCrossDetector`, `TPSmartEventDetector`.
- **Media port 8800:**
  - Digest auth with the upper-hex SHA-256 password, then `Key-Exchange` nonce. AES key = MD5(nonce:hashedPw), IV = MD5(user:nonce). JSON parts are plaintext; `video/mp2t` parts are encrypted.
  - A `download` streams a range as fast as acked (window 50).
  - `talk` (`half_duplex`) takes plaintext `audio/mp2t` parts (stream type 0x90, PCMA).
- **Recordings:** one-minute files, 4K HEVC at ~1.4 Mbit/s plus G.711, regardless of channel. `searchDetectionList` gives detection spans for the timeline.

## Status

1. ✅ Probe and `tapo` crate.
2. ✅ Hub: axum, config, control passthrough with allowlist, PWA serving.
3. ✅ Live view: H.264 720p and HEVC 4K passthrough, G.711 audio, PTZ gestures.
4. ✅ Events: ONVIF PullPoint, merging, log, SSE, ntfy, camera clock sync.
5. ✅ SD card: timeline, paced WebRTC playback at 1–8×, download. Per-clip delete is not exposed by the camera.
6. ✅ Push-to-talk (session flow verified; audibility to be confirmed by ear).
7. ✅ Packaging: distroless image (40 MB), CI and release workflows, archbtw module proposal in `deploy/`.
