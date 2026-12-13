# tapocam

**Purpose:** tapocam — hub and PWA for the Tapo C260 (live view over WebRTC, PTZ, detections pushed to ntfy, SD-card playback, push-to-talk), served at `cam.home.<domain>`.

Rust hub in a distroless image (about 40 MB, uid 65532), `Network=host`:

- HTTP on `127.0.0.1:8085` behind Caddy.
- WebRTC on UDP 8189 at the LAN address (opened to `@local4` by `tapocam.nft`). Tailnet clients reach it through the advertised /32 route.
- Talks to the camera on 443 (control), 554 (RTSP), 2020 (ONVIF) and 8800 (media).
- The camera has no internet: the hub sets its clock over ONVIF every 6 h.

**Hardening:** `UserNS` is left out (a user namespace cannot own the host network namespace), so it has a `lint/quadlet-exceptions.txt` entry. It runs as a fixed non-root uid instead, read-only, with all capabilities dropped.

**Data:** `/srv/tapocam/data/events.jsonl` (the event log).

## Secrets

sops key `tapocam_env` in `secrets/vsm-homelab/system.yaml`, EnvironmentFile syntax:

```
TAPO_USERNAME=<camera account user>
TAPO_PASS=<camera account password>
TAPOCAM_NTFY_TOKEN=tk_<write-only token for topic tapocam>
TAPOCAM_PUBLIC_URL=https://cam.home.<domain>
```

Create the ntfy publisher the same way as Gatus and Diun (runbook server-first-boot §5):

```
ntfy user add tapocam
ntfy access tapocam tapocam write-only
ntfy token add tapocam
```

Then give `vsm` read access to `tapocam` and subscribe to it on the phone.

## Wiring outside this module

- **Caddyfile:**

  ```
  # tapocam (svc/tapocam)
  @cam host cam.home.@DOMAIN@
  handle @cam {
      reverse_proxy 127.0.0.1:8085
  }
  ```

- **`lint/quadlet-exceptions.txt`:** `tapocam.container UserNS`
- **Diun `images.yml`:** `- name: ghcr.io/vincentserpoul/tapocam:0.1.0` with `include_tags: ["^\d+\.\d+\.\d+$"]`
- **Gatus:** endpoint `https://cam.home.@DOMAIN@/api/health`, expecting `[STATUS] == 200` and `[BODY] == ok`.
- **AdGuard / split DNS:** already covered by the `*.home` wildcard.
- **`hosts/vsm-homelab/modules`:** add `svc/tapocam`.
