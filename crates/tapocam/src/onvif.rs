//! Minimal ONVIF event client: one `PullPoint` subscription, long-polled.
//! Only what the C260 needs: WS-Security digest auth and `SimpleItem` parsing.

use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use rand::RngExt as _;
use sha1::{Digest as _, Sha1};

/// One ONVIF notification, e.g. topic `RuleEngine/PeopleDetector/People`
/// with data `IsPeople=true`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub topic: String,
    pub items: Vec<(String, String)>,
}

impl Notification {
    /// The `Is*` boolean that says whether the condition started or ended.
    pub fn state(&self) -> Option<(&str, bool)> {
        self.items
            .iter()
            .find(|(k, _)| k.starts_with("Is"))
            .map(|(k, v)| (k.as_str(), v == "true" || v == "1"))
    }
}

#[derive(Debug)]
pub struct Client {
    http: reqwest::Client,
    service: String,
    username: String,
    password: String,
}

/// UTC now as (year, month, day, hour, minute, second), without a date crate.
fn utc_parts() -> (i64, i64, i64, u64, u64, u64) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (days, rem) = (secs / 86_400, secs % 86_400);
    let (y, m, d) = civil_from_days(i64::try_from(days).unwrap_or_default());
    (y, m, d, rem / 3600, rem % 3600 / 60, rem % 60)
}

fn now_utc() -> String {
    let (y, m, d, hh, mm, ss) = utc_parts();
    format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
}

/// Howard Hinnant's days-to-civil algorithm.
const fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + if m <= 2 { 1 } else { 0 }, m, d)
}

/// Text content of the first `<prefix:name ...>` element.
fn element<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = xml;
    loop {
        let open = rest.find('<')?;
        rest = rest.get(open.checked_add(1)?..)?;
        let tag_end = rest.find(['>', ' ', '/'])?;
        let tag = rest.get(..tag_end)?;
        if tag.rsplit(':').next() == Some(name) {
            let body = rest.get(rest.find('>')?.checked_add(1)?..)?;
            return body.get(..body.find("</")?);
        }
    }
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let key = format!(" {name}=\"");
    let start = tag.find(&key)?.checked_add(key.len())?;
    let rest = tag.get(start..)?;
    rest.get(..rest.find('"')?)
}

/// Splits a `PullMessagesResponse` into notifications.
pub fn parse_notifications(xml: &str) -> Vec<Notification> {
    xml.split("NotificationMessage>")
        .filter_map(|chunk| {
            let topic = element(chunk, "Topic")?.trim();
            let topic = topic.split_once(':').map_or(topic, |(_, t)| t).to_owned();
            let data = chunk
                .find("Data>")
                .and_then(|i| chunk.get(i..))
                .unwrap_or_default();
            let items = data
                .split("SimpleItem")
                .skip(1)
                .filter_map(|t| Some((attr(t, "Name")?.to_owned(), attr(t, "Value")?.to_owned())))
                .collect();
            Some(Notification { topic, items })
        })
        .collect()
}

impl Client {
    pub fn new(host: &str, username: &str, password: &str) -> Result<Self, reqwest::Error> {
        Ok(Self {
            // The camera's event server misbehaves on reused connections.
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(30))
                .pool_max_idle_per_host(0)
                .build()?,
            service: format!("http://{host}:2020/onvif/service"),
            username: username.to_owned(),
            password: password.to_owned(),
        })
    }

    fn security(&self) -> String {
        let nonce: [u8; 16] = rand::rng().random();
        let created = now_utc();
        let mut h = Sha1::new();
        h.update(nonce);
        h.update(created.as_bytes());
        h.update(self.password.as_bytes());
        let digest = B64.encode(h.finalize());
        format!(
            r#"<s:Header><wsse:Security xmlns:wsse="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-secext-1.0.xsd" xmlns:wsu="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-utility-1.0.xsd"><wsse:UsernameToken><wsse:Username>{}</wsse:Username><wsse:Password Type="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-username-token-profile-1.0#PasswordDigest">{digest}</wsse:Password><wsse:Nonce EncodingType="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-soap-message-security-1.0#Base64Binary">{}</wsse:Nonce><wsu:Created>{created}</wsu:Created></wsse:UsernameToken></wsse:Security></s:Header>"#,
            self.username,
            B64.encode(nonce)
        )
    }

    async fn soap(&self, url: &str, body: &str) -> Result<String, String> {
        let env = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope" xmlns:wsa="http://www.w3.org/2005/08/addressing">{}<s:Body>{body}</s:Body></s:Envelope>"#,
            self.security()
        );
        let r = self
            .http
            .post(url)
            .header("Content-Type", "application/soap+xml; charset=utf-8")
            .body(env)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let status = r.status();
        let text = r.text().await.map_err(|e| e.to_string())?;
        if status.is_success() {
            Ok(text)
        } else {
            Err(format!(
                "HTTP {status}: {}",
                text.chars().take(300).collect::<String>()
            ))
        }
    }

    /// Creates a `PullPoint` subscription and returns its address.
    pub async fn subscribe(&self) -> Result<String, String> {
        let xml = self
            .soap(
                &self.service,
                r#"<CreatePullPointSubscription xmlns="http://www.onvif.org/ver10/events/wsdl"><InitialTerminationTime>PT2M</InitialTerminationTime></CreatePullPointSubscription>"#,
            )
            .await?;
        element(&xml, "Address")
            .map(|a| a.trim().to_owned())
            .ok_or_else(|| "no subscription address".into())
    }

    /// Long-polls for up to 10 s.
    pub async fn pull(&self, address: &str) -> Result<Vec<Notification>, String> {
        let xml = self
            .soap(
                address,
                r#"<PullMessages xmlns="http://www.onvif.org/ver10/events/wsdl"><Timeout>PT10S</Timeout><MessageLimit>32</MessageLimit></PullMessages>"#,
            )
            .await?;
        Ok(parse_notifications(&xml))
    }

    /// The C260 has few subscription slots and a stale one breaks new
    /// pulls, so always release ours.
    pub async fn unsubscribe(&self, address: &str) {
        let _ = self
            .soap(
                address,
                r#"<Unsubscribe xmlns="http://docs.oasis-open.org/wsn/b-2"/>"#,
            )
            .await;
    }

    /// Sets the camera clock to this host's UTC time. The camera has no
    /// internet (blocked at the router), so no NTP: without this its
    /// recordings drift. The camera keeps its own time zone.
    pub async fn sync_clock(&self) -> Result<(), String> {
        let (y, m, d, hh, mm, ss) = utc_parts();
        let body = format!(
            r#"<SetSystemDateAndTime xmlns="http://www.onvif.org/ver10/device/wsdl" xmlns:tt="http://www.onvif.org/ver10/schema"><DateTimeType>Manual</DateTimeType><DaylightSavings>false</DaylightSavings><UTCDateTime><tt:Time><tt:Hour>{hh}</tt:Hour><tt:Minute>{mm}</tt:Minute><tt:Second>{ss}</tt:Second></tt:Time><tt:Date><tt:Year>{y}</tt:Year><tt:Month>{m}</tt:Month><tt:Day>{d}</tt:Day></tt:Date></UTCDateTime></SetSystemDateAndTime>"#
        );
        self.soap(&self.service, &body).await.map(|_| ())
    }

    pub async fn renew(&self, address: &str) -> Result<(), String> {
        self.soap(
            address,
            r#"<Renew xmlns="http://docs.oasis-open.org/wsn/b-2"><TerminationTime>PT2M</TerminationTime></Renew>"#,
        )
        .await
        .map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_800), (2026, 12, 13));
    }

    #[test]
    fn parses_pull_response() {
        let xml = r#"<tev:PullMessagesResponse><wsnt:NotificationMessage><wsnt:Topic Dialect="x">tns1:RuleEngine/PeopleDetector/People</wsnt:Topic><wsnt:Message><tt:Message UtcTime="2026-12-13T05:00:00Z"><tt:Source><tt:SimpleItem Name="Rule" Value="MyPeopleDetectorRule"/></tt:Source><tt:Data><tt:SimpleItem Name="IsPeople" Value="true"/></tt:Data></tt:Message></wsnt:Message></wsnt:NotificationMessage></tev:PullMessagesResponse>"#;
        let n = parse_notifications(xml);
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].topic, "RuleEngine/PeopleDetector/People");
        assert_eq!(n[0].state(), Some(("IsPeople", true)));
    }
}
