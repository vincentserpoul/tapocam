use std::net::{IpAddr, SocketAddr, UdpSocket};

use clap::Parser;

#[derive(Debug, Clone, Parser)]
#[command(version, about)]
pub struct Config {
    /// Camera host or IP.
    #[arg(long, env = "TAPOCAM_CAMERA", default_value = "192.168.50.240")]
    pub camera: String,
    /// Camera account (RTSP). With Third-Party Compatibility on, the control
    /// API accepts the same password.
    #[arg(long, env = "TAPO_USERNAME")]
    pub username: String,
    #[arg(long, env = "TAPO_PASS", hide_env_values = true)]
    pub password: String,
    /// HTTP listen address (Caddy proxies to it).
    #[arg(long, env = "TAPOCAM_HTTP", default_value = "127.0.0.1:8080")]
    pub http: SocketAddr,
    /// WebRTC UDP port: one socket shared by all viewers.
    #[arg(long, env = "TAPOCAM_UDP_PORT", default_value_t = 8189)]
    pub udp_port: u16,
    /// IPs announced to browsers as WebRTC candidates (comma separated).
    /// Defaults to the address this host uses to reach the camera (its LAN
    /// address) plus its Tailscale address when it has one.
    #[arg(long, env = "TAPOCAM_ICE_IP", value_delimiter = ',')]
    pub ice_ip: Vec<IpAddr>,
    /// Built PWA to serve.
    #[arg(long, env = "TAPOCAM_WEB_DIR", default_value = "web/dist")]
    pub web_dir: String,
    /// ntfy topic URL for alerts, e.g. <http://127.0.0.1:2586/tapocam>.
    #[arg(long, env = "TAPOCAM_NTFY_URL")]
    pub ntfy_url: Option<String>,
    #[arg(long, env = "TAPOCAM_NTFY_TOKEN", hide_env_values = true)]
    pub ntfy_token: Option<String>,
    /// Event kinds pushed to ntfy (motion is logged but too noisy to push by default).
    #[arg(
        long,
        env = "TAPOCAM_NOTIFY",
        default_value = "person,pet,vehicle,tamper,linecross,babycry,bark,meow,glass,smart"
    )]
    pub notify: String,
    /// Shown in notifications.
    #[arg(long, env = "TAPOCAM_CAMERA_NAME", default_value = "Living room")]
    pub camera_name: String,
    /// Public URL of the PWA, used as the notification click target.
    #[arg(long, env = "TAPOCAM_PUBLIC_URL")]
    pub public_url: Option<String>,
    /// OIDC issuer (e.g. Authelia). Unset: no login (local development only).
    #[arg(long, env = "TAPOCAM_OIDC_ISSUER")]
    pub oidc_issuer: Option<String>,
    #[arg(long, env = "TAPOCAM_OIDC_CLIENT_ID", default_value = "tapocam")]
    pub oidc_client_id: String,
    #[arg(long, env = "TAPOCAM_OIDC_CLIENT_SECRET", hide_env_values = true)]
    pub oidc_client_secret: Option<String>,
    /// Where snapshots and the event log are kept.
    #[arg(long, env = "TAPOCAM_DATA_DIR", default_value = "data")]
    pub data_dir: String,
}

impl Config {
    /// The configured ICE IP, or the local address routed towards the camera.
    pub fn ice_ips(&self) -> std::io::Result<Vec<IpAddr>> {
        if !self.ice_ip.is_empty() {
            return Ok(self.ice_ip.clone());
        }
        let mut ips = vec![route_source((self.camera.as_str(), 554))?];
        // Tailscale's resolver address is only routed when this host is on a tailnet.
        if let Ok(ts) = route_source(("100.100.100.100", 53))
            && is_tailscale(ts)
            && !ips.contains(&ts)
        {
            ips.push(ts);
        }
        Ok(ips)
    }

    pub fn rtsp_url(&self, stream: crate::media::Quality) -> String {
        format!("rtsp://{}:554/{}", self.camera, stream.path())
    }
}

/// The local address the kernel would use to reach `target`.
fn route_source(target: impl std::net::ToSocketAddrs) -> std::io::Result<IpAddr> {
    let probe = UdpSocket::bind("0.0.0.0:0")?;
    probe.connect(target)?;
    Ok(probe.local_addr()?.ip())
}

/// Tailscale hands out addresses from the CGNAT range 100.64.0.0/10.
const fn is_tailscale(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            a == 100 && (b & 0xC0) == 64
        }
        IpAddr::V6(_) => false,
    }
}
