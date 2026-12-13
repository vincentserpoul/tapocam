# tapocam

**Purpose:** tapocam — hub and PWA for the Tapo C260 (live view over WebRTC, PTZ, detections pushed to ntfy, SD-card playback, push-to-talk), served at `cam.home.<domain>`.

Rust hub in a distroless image (about 40 MB, uid 65532), `Network=host`:

- HTTP on `127.0.0.1:8085` behind Caddy.
- WebRTC on UDP 8189 at the LAN address (opened to `@local4` by `tapocam.nft`). Tailnet clients reach it through the advertised /32 route.
- Talks to the camera on 443 (control), 554 (RTSP), 2020 (ONVIF) and 8800 (media).
- The camera has no internet: the hub sets its clock over ONVIF every 6 h.

**Hardening:** `UserNS` is left out (a user namespace cannot own the host network namespace), so it has a `lint/quadlet-exceptions.txt` entry. It runs as a fixed non-root uid instead, read-only, with all capabilities dropped.

**Login:** OIDC against Authelia (`two_factor`): authorization code with PKCE, then a 30-day `HttpOnly; Secure` session cookie. Only `/api/health`, `/auth/*` and the PWA install files are public. Without `TAPOCAM_OIDC_ISSUER` the hub runs with no login (local development only).

**Data:** `/srv/tapocam/data/events.jsonl` (the event log) and `sessions.json` (hashed session tokens).

## Secrets

sops key `tapocam_env` in `secrets/vsm-homelab/system.yaml`, EnvironmentFile syntax:

```
TAPO_USERNAME=<camera account user>
TAPO_PASS=<camera account password>
TAPOCAM_NTFY_TOKEN=tk_<write-only token for topic tapocam>
TAPOCAM_OIDC_CLIENT_SECRET=<plaintext client secret, see below>
```

Generate the OIDC client secret: `podman exec authelia authelia crypto hash generate pbkdf2 --variant sha512 --random --random.length 72`. The plaintext goes here; the digest goes in Authelia's client entry.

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

- **Authelia `configuration.yml`:** add to `identity_providers.oidc.clients`:

  ```yaml
  - client_id: 'tapocam'
    client_name: 'tapocam'
    client_secret: '<pbkdf2 digest>'
    public: false
    authorization_policy: 'two_factor'
    require_pkce: true
    pkce_challenge_method: 'S256'
    redirect_uris:
      - 'https://cam.home.@DOMAIN@/auth/callback'
    scopes: ['openid', 'profile']
    response_types: ['code']
    grant_types: ['authorization_code']
    access_token_signed_response_alg: 'none'
    userinfo_signed_response_alg: 'none'
    token_endpoint_auth_method: 'client_secret_basic'
  ```

- **`lint/quadlet-exceptions.txt`:** `tapocam.container UserNS`
- **Diun `images.yml`:** `- name: ghcr.io/vincentserpoul/tapocam:0.1.0` with `include_tags: ["^\d+\.\d+\.\d+$"]`
- **Gatus:** endpoint `https://cam.home.@DOMAIN@/api/health`, expecting `[STATUS] == 200` and `[BODY] == ok`.
- **AdGuard / split DNS:** already covered by the `*.home` wildcard.
- **`hosts/vsm-homelab/modules`:** add `svc/tapocam`.
