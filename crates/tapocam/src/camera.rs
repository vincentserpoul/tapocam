//! Which control-API methods the PWA may call through `/api/camera`.
//!
//! The hub sits behind Authelia, but this still blocks calls that could lock
//! us out or brick the camera (accounts, firmware, reset, reboot, cloud).

const ALLOWED_PREFIXES: &[&str] = &[
    "get",
    "set",
    "search",
    "motorMove",
    "cruiseMove",
    "cruiseStop",
    "manualCalibrate",
    "motorMoveToPreset",
    "motorCalibrate",
    "addMotorPostion",
    "deletePreset",
    "deleteRecord",
    "deleteVideo",
    "playerHeartbeat",
];

/// Camel-case words that make a method off-limits wherever they appear.
const DENIED_WORDS: &[&str] = &[
    "account", "password", "firmware", "upgrade", "reset", "reboot", "cloud", "factory", "format",
];

/// Splits `setFirmwareUpgrade` into `set`, `firmware`, `upgrade`.
fn words(method: &str) -> impl Iterator<Item = String> + '_ {
    method
        .split(|c: char| c.is_ascii_uppercase())
        .zip(std::iter::once(None).chain(method.chars().filter(char::is_ascii_uppercase).map(Some)))
        .map(|(rest, head)| head.map_or_default(|h| h.to_ascii_lowercase().to_string()) + rest)
}

pub fn allowed(method: &str) -> bool {
    ALLOWED_PREFIXES.iter().any(|p| method.starts_with(p))
        && !words(method).any(|w| DENIED_WORDS.contains(&w.as_str()))
}

#[cfg(test)]
mod tests {
    use super::allowed;

    #[test]
    fn allowlist() {
        assert!(allowed("getDeviceInfo"));
        assert!(allowed("setLensMaskConfig"));
        assert!(allowed("motorMove"));
        assert!(allowed("getPresetConfig"));
        assert!(!allowed("setAccountConfig"));
        assert!(!allowed("rebootDevice"));
        assert!(!allowed("setFirmwareUpgrade"));
        assert!(!allowed("formatSdCard"));
        assert!(!allowed("changeAdminPassword"));
    }
}
