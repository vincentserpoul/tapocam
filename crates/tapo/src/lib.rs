//! Local client for TP-Link Tapo cameras (tested on a C260, firmware 1.3.2).
//!
//! Speaks the camera's control API on HTTPS :443: a two-step "secure" login
//! (`encrypt_type` 3) followed by AES-encrypted `securePassthrough` requests.
//! Streams (RTSP :554), ONVIF (:2020) and the media port (:8800) are separate.

mod client;
pub mod crypto;
mod error;
pub mod stream;

pub use client::{Client, Credentials, Request};
pub use error::Error;
pub use stream::{MediaSession, Part};
