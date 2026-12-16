# tapocam

A self-hosted hub and PWA for a TP-Link **Tapo C260**: low-latency live view, PTZ, detection alerts on ntfy, SD-card playback and push-to-talk. It works from a desktop browser or an Android phone (landscape-first), on the LAN or over Tailscale.

```
browser (PWA) ──HTTPS──► reverse proxy ──► tapocam hub ──► camera
             ◄──WebRTC (UDP 8189): the camera's own H.264/HEVC + G.711, never transcoded
```

## Features

- **Live view:** WebRTC passthrough with ~0.4 s to first frame and an ~8 ms jitter buffer. 720p H.264 by default. The **4K** toggle switches to HEVC when the browser can decode it.
- **PTZ:** pad (hold to move), drag the picture, double-tap to centre, arrow keys.
- **Detections:** person, motion, tamper, line crossing and smart events (pet, vehicle, sounds) arrive over ONVIF. Re-triggers within 20 s merge into one event. Events go to a log, a live banner and ntfy, with a cooldown per kind.
- **SD card:** day picker, 24 h timeline with detection marks, playback at 1–8× (paced by the hub), ±30 s jumps, original `.ts` download.
- **Push-to-talk:** hold the button (or Space). The microphone goes to the camera speaker over the media port.
- **Settings:** privacy mode, every detector and motion sensitivity, auto-tracking and its targets, night vision, flip, anti-flicker, lens correction, date overlay, alarm (siren/light, volume, duration, which detections trigger it), recording schedule and loop recording, LED, speaker and mic volume.
- **Presets & patrol:** save, recall and delete positions; horizontal or vertical sweep; motor calibration.
- **SD card:** status and free space in the recordings panel. The C260 has no manual siren and no per-clip delete over the local API.
- **Camera clock:** set over ONVIF, because the camera is blocked from the internet and has no NTP.

## Layout

| Path | What |
|---|---|
| `crates/tapo` | Camera client: secure login and encrypted control API; media port (:8800) for downloads and talk |
| `crates/tapocam` | Hub: axum, RTSP (retina) to WebRTC (str0m), ONVIF events, playback, talk, ntfy |
| `web/` | Svelte 5 PWA (~28 kB gzipped JS) |
| `deploy/archbtw/svc/tapocam` | Podman quadlet module for vsm-homelab (proposal) |
| `docs/DESIGN.md` | Architecture, camera facts, protocol notes |

## Run locally

```bash
cp .env.example .env          # camera account user and password
just web-install && just web-build
just run                      # hub on 127.0.0.1:8080, WebRTC on <LAN IP>:8189
# or, hot reload for the PWA:
just web-dev                  # http://localhost:5173, proxies /api to the hub
```

Configuration is all flags or env vars (`tapocam --help`):

- `TAPOCAM_CAMERA`, `TAPOCAM_HTTP`, `TAPOCAM_UDP_PORT`, `TAPOCAM_ICE_IP` (comma separated; default: the LAN address plus the Tailscale address)
- `TAPOCAM_NTFY_URL`, `TAPOCAM_NTFY_TOKEN`, `TAPOCAM_NOTIFY` (kinds to push)
- `TAPOCAM_PUBLIC_URL`, `TAPOCAM_DATA_DIR`
- `TAPOCAM_OIDC_ISSUER`, `TAPOCAM_OIDC_CLIENT_ID`, `TAPOCAM_OIDC_CLIENT_SECRET`: OIDC login (for example Authelia). Unset means no login, for local use only.

The microphone (push-to-talk) needs a secure context: `https://` or `localhost`.

## Container

```bash
just image                    # podman build -t tapocam:dev .
podman run --rm --network host --env-file env.unquoted tapocam:dev
```

`podman --env-file` keeps quotes literally, so the values must be unquoted. A systemd `EnvironmentFile` strips them.

## Development

`just dev` runs check, clippy and tests; `just ci` runs the full suite including `web-lint`. Lints are strict (copied from miniflept): no `unwrap`, `expect`, indexing, float arithmetic or `as` truncation outside tests.

## Releases

Pushing a `vX.Y.Z` tag (cut with `just release X.Y.Z`) publishes the image. Every Monday `.github/workflows/weekly-release.yml` updates `Cargo.lock` and `web/package-lock.json`, checks the result and, if anything changed, tags a patch release the same way. The image pin in `deploy/` is still bumped by hand.

## Troubleshooting

- **Page loads but the video never starts:** the browser cannot send UDP to the hub (port 8189, on the LAN and Tailscale addresses). GrapheneOS's Vanadium blocks it by default ("Disabled non-proxied UDP"): set Settings → Privacy and security → WebRTC IP handling policy to "Default public interface only". The hub logs `viewer never connected` in that case.
- **Recordings or 4K don't play:** the browser has no HEVC decoder (desktop Chromium without hardware decoding). Download the `.ts` instead.
