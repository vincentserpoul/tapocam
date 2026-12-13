# tapocam

**Purpose:** tapocam — hub and PWA for the Tapo C260 (WebRTC live view, PTZ, detections to ntfy, SD-card playback, push-to-talk), served at `cam.home.<domain>`.

Distroless image (uid 65532, read-only), `Network=host`: HTTP on `127.0.0.1:8085` behind Caddy, WebRTC media on UDP 8189 at the LAN address (`tapocam.nft` opens it to `@local4`; tailnet viewers come in on `tailscale0` through the /32 route). It reaches the camera on 443, 554, 2020 and 8800, and sets the camera's clock over ONVIF every 6 h (the camera has no internet). No `UserNS` (a user namespace cannot own the host's network namespace): entry in `lint/quadlet-exceptions.txt`. SIGTERM releases the camera's ONVIF subscription slot, hence `TimeoutStopSec=20`.

Login is OIDC against svc/authelia (client `tapocam`, `two_factor`, PKCE); sessions last 30 days and are kept, hashed, in `/srv/tapocam/data/sessions.json` next to the event log. `GET /api/health` is public for Gatus.

Notifications need a publisher token (runbook server-first-boot §5): `ntfy user add tapocam`, `ntfy access tapocam tapocam write-only`, `ntfy token add tapocam`, then `TAPOCAM_NTFY_TOKEN=` in `tapocam_env` and read access to `tapocam` for `vsm`. Without it detections are only logged in the app.
