//! Network settings, independent from the camera profile and video settings.
use serde::Deserialize;
use std::{
    error::Error,
    fs,
    net::Ipv4Addr,
    path::{Path, PathBuf},
};

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct NetworkConfig {
    pub web_bind: Ipv4Addr,
    pub web_port: u16,
    pub rtsp_port: u16,
    pub hls_port: u16,
    pub webrtc_port: u16,
    pub webrtc_udp_port: u16,
    pub tls_cert: Option<PathBuf>,
    pub tls_key: Option<PathBuf>,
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
            tls_cert: None,
            tls_key: None,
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
        match (&self.tls_cert, &self.tls_key) {
            (None, None) => {}
            (Some(cert), Some(key)) => {
                for path in [cert, key] {
                    if !path.is_absolute()
                        || !path.is_file()
                        || path
                            .to_str()
                            .is_none_or(|s| s.chars().any(char::is_control))
                    {
                        return Err(
                            "TLS requires existing absolute UTF-8 certificate and key file paths"
                                .into(),
                        );
                    }
                }
            }
            _ => return Err("Configure both tls_cert and tls_key, or neither".into()),
        }
        Ok(())
    }

    pub(super) fn tls_enabled(&self) -> bool {
        self.tls_cert.is_some() && self.tls_key.is_some()
    }
    pub(super) fn scheme(&self) -> &'static str {
        if self.tls_enabled() { "https" } else { "http" }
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
    fn rejects_incomplete_tls_configuration() {
        let cfg: NetworkConfig = toml::from_str("tls_cert = 'cert.pem'").unwrap();
        assert!(cfg.validate().is_err());
        assert!(!NetworkConfig::default().tls_enabled());
    }
    #[test]
    fn rejects_zero_port() {
        let cfg: NetworkConfig = toml::from_str("webrtc_udp_port = 0").unwrap();
        assert!(cfg.validate().is_err());
    }
}
