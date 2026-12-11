//! Network settings, independent from the camera profile and video settings.
use serde::Deserialize;
use std::{error::Error, fs, net::Ipv4Addr, path::Path};

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct NetworkConfig {
    pub web_bind: Ipv4Addr,
    pub web_port: u16,
    pub rtsp_port: u16,
    pub hls_port: u16,
    pub webrtc_port: u16,
    pub webrtc_udp_port: u16,
}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            web_bind: Ipv4Addr::LOCALHOST,
            web_port: 8080,
            rtsp_port: 8554,
            hls_port: 8888,
            webrtc_port: 8889,
            webrtc_udp_port: 8189,
        }
    }
}

impl NetworkConfig {
    pub(super) fn load(path: &Path) -> Result<Self, Box<dyn Error>> {
        let config: Self = match fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(error) => return Err(error.into()),
        };
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<(), Box<dyn Error>> {
        let mut tcp = [
            self.web_port,
            self.rtsp_port,
            self.hls_port,
            self.webrtc_port,
        ];
        if tcp.contains(&0) || self.webrtc_udp_port == 0 {
            return Err("Network ports must be nonzero".into());
        }
        tcp.sort_unstable();
        if tcp.windows(2).any(|p| p[0] == p[1]) {
            return Err("Web, RTSP, HLS and WebRTC TCP ports must be distinct".into());
        }
        Ok(())
    }

    pub(super) fn web_credentials(&self) -> Result<Option<Vec<u8>>, Box<dyn Error>> {
        match std::env::var("ZWO_WEB_PASSWORD") {
            Ok(password) => {
                if password.len() < 8 || !password.bytes().all(|b| b.is_ascii_graphic()) {
                    return Err("ZWO_WEB_PASSWORD must contain at least 8 printable non-space ASCII characters".into());
                }
                Ok(Some(format!("admin:{password}").into_bytes()))
            }
            Err(std::env::VarError::NotPresent) if self.web_bind.is_loopback() => Ok(None),
            Err(std::env::VarError::NotPresent) => Err("Remote control requires ZWO_WEB_PASSWORD (at least 8 characters); use a trusted encrypted network".into()),
            Err(error) => Err(error.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_defaults_and_custom_ports() {
        let cfg: NetworkConfig = toml::from_str("web_port = 8081").unwrap();
        assert_eq!(cfg.web_bind, Ipv4Addr::LOCALHOST);
        assert_eq!(cfg.web_port, 8081);
        assert!(cfg.validate().is_ok());
    }
    #[test]
    fn rejects_colliding_tcp_ports() {
        let cfg: NetworkConfig = toml::from_str("web_port = 8554").unwrap();
        assert!(cfg.validate().is_err());
    }
    #[test]
    fn rejects_zero_port() {
        let cfg: NetworkConfig = toml::from_str("webrtc_udp_port = 0").unwrap();
        assert!(cfg.validate().is_err());
    }
}
