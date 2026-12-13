# CLAUDE.md

Guidance for Claude Code in this repository.

## Project

Rust hub (`crates/tapocam`) + camera client (`crates/tapo`) + Svelte 5 PWA (`web/`) for a Tapo C260 at 192.168.50.240. See README.md and docs/DESIGN.md (protocols, camera facts).

## Commands

```bash
just dev            # check + clippy + test
just run            # hub against the camera (reads .env)
just web-build / just web-dev / just web-lint
just probe getDeviceInfo '{"device_info":{"name":["basic_info"]}}'   # one control-API call
TAPOCAM_TS_SAMPLE=rec.ts cargo test real_recording                   # demuxer on a real file
TAPOCAM_TALK_TEST=1 cargo test talk_tone                             # beeps the camera speaker
```

## Rules

- Lints as in miniflept: `-D warnings`, no unwrap/expect/indexing/float/`as` truncation in non-test code. `cognitive_complexity` is inflated by `tracing` macros: split functions first, and `#[expect]` with that reason only when needed.
- **Camera lockout:** the control API locks the account after 10 failed logins. `Client::login` checks `device_confirm` before sending a digest. Never loop on login errors.
- **ONVIF:** the camera has few subscription slots and a stale one breaks new pulls. Always unsubscribe (on errors and on SIGTERM); keep terminations short (PT2M).
- The control API rejects unknown methods with -40209. This firmware rejects legacy `{"method":"do",...}` commands (-40107), so there is no manual siren; `just probe legacy '{...}'` sends one for testing. PTZ is `motorMove` (+x right, +y up), `cruiseMove`/`cruiseStop`.
- `/api/camera` is an allowlisted passthrough (`camera.rs`); keep account, firmware, reset, reboot, cloud and format calls blocked.
- Never transcode video: browsers get the camera's own H.264/HEVC. SD recordings are HEVC-only.
