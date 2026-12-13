//! Ephemeral, server-side sessions for the web control panel.
use crate::auth::AuthStore;
use axum::http::{HeaderMap, HeaderValue, header};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use rand_core::{OsRng, RngCore};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

pub(super) type AuthState = Option<Arc<tokio::sync::Mutex<SessionAuth>>>;
const LIFETIME: Duration = Duration::from_secs(12 * 60 * 60);
const MAX_SESSIONS: usize = 32;
const HTTP_COOKIE: &str = "zwo_session_http";
const HTTPS_COOKIE: &str = "__Host-zwo_session";

fn cookie_name(secure: bool) -> &'static str {
    if secure { HTTPS_COOKIE } else { HTTP_COOKIE }
}

pub(super) struct SessionAuth {
    pub(super) store: AuthStore,
    sessions: HashMap<String, Instant>,
    retry_after: Option<Instant>,
}
impl SessionAuth {
    pub(super) fn new(store: AuthStore) -> Self {
        Self {
            store,
            sessions: HashMap::new(),
            retry_after: None,
        }
    }
    pub(super) fn rate_limited(&self) -> bool {
        self.retry_after.is_some_and(|until| Instant::now() < until)
    }
    pub(super) fn failed_attempt(&mut self) {
        self.retry_after = Some(Instant::now() + Duration::from_secs(2));
    }
    pub(super) fn contains(&mut self, token: &str) -> bool {
        self.sessions.retain(|_, expiry| *expiry > Instant::now());
        self.sessions.contains_key(token)
    }
    pub(super) fn create(&mut self) -> Result<String, &'static str> {
        self.sessions.retain(|_, expiry| *expiry > Instant::now());
        let mut bytes = [0_u8; 32];
        OsRng
            .try_fill_bytes(&mut bytes)
            .map_err(|_| "loginUnavailable")?;
        let token = URL_SAFE_NO_PAD.encode(bytes);
        if self.sessions.len() >= MAX_SESSIONS
            && let Some(oldest) = self
                .sessions
                .iter()
                .min_by_key(|(_, expiry)| **expiry)
                .map(|(key, _)| key.clone())
        {
            self.sessions.remove(&oldest);
        }
        self.sessions
            .insert(token.clone(), Instant::now() + LIFETIME);
        Ok(token)
    }
    pub(super) fn revoke(&mut self, token: &str) {
        self.sessions.remove(token);
    }
    pub(super) fn revoke_all(&mut self) {
        self.sessions.clear();
    }
}

pub(super) fn token(headers: &HeaderMap, secure: bool) -> Option<String> {
    let mut found = None;
    for value in headers.get_all(header::COOKIE).iter() {
        for pair in value.to_str().ok()?.split(';') {
            let Some((name, value)) = pair.trim().split_once('=') else {
                continue;
            };
            if name == cookie_name(secure) {
                if found.is_some()
                    || value.len() != 43
                    || !value
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                {
                    return None;
                }
                found = Some(value.to_owned());
            }
        }
    }
    found
}

pub(super) fn cookie(token: Option<&str>, secure: bool) -> HeaderValue {
    let name = cookie_name(secure);
    let secure = if secure { "; Secure" } else { "" };
    let value = match token {
        Some(token) => {
            format!("{name}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age=43200{secure}")
        }
        None => format!("{name}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0{secure}"),
    };
    HeaderValue::from_str(&value).expect("session cookies contain only ASCII")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expiry_capacity_and_revocation() {
        let dir = tempfile::tempdir().unwrap();
        let store = AuthStore::load(
            dir.path().join("auth.phc"),
            false,
            Some("test-password".into()),
        )
        .unwrap()
        .unwrap();
        let mut auth = SessionAuth::new(store);
        let first = auth.create().unwrap();
        assert!(auth.contains(&first));
        auth.sessions.insert(first.clone(), Instant::now());
        assert!(!auth.contains(&first));
        for _ in 0..MAX_SESSIONS + 1 {
            auth.create().unwrap();
        }
        assert_eq!(auth.sessions.len(), MAX_SESSIONS);
        let second = auth.create().unwrap();
        assert!(auth.contains(&second));
        auth.revoke(&second);
        assert!(!auth.contains(&second));
        auth.revoke_all();
        assert!(auth.sessions.is_empty());
        auth.failed_attempt();
        assert!(auth.rate_limited());
    }

    #[test]
    fn cookie_attributes_and_ambiguous_values() {
        let id = "a".repeat(43);
        for secure in [false, true] {
            let name = cookie_name(secure);
            let other = cookie_name(!secure);
            let mut headers = HeaderMap::new();
            headers.insert(
                header::COOKIE,
                HeaderValue::from_str(&format!("zwo_session={id}; {other}={id}")).unwrap(),
            );
            assert!(token(&headers, secure).is_none());
            headers.append(
                header::COOKIE,
                HeaderValue::from_str(&format!("{name}={id}")).unwrap(),
            );
            assert_eq!(token(&headers, secure), Some(id.clone()));
            headers.append(
                header::COOKIE,
                HeaderValue::from_str(&format!("{name}={id}")).unwrap(),
            );
            assert!(token(&headers, secure).is_none());
            let value = cookie(Some(&id), secure);
            let value = value.to_str().unwrap();
            assert!(value.starts_with(&format!("{name}=")));
            for attr in ["HttpOnly", "SameSite=Strict", "Max-Age=43200", "Path=/"] {
                assert!(value.contains(attr));
            }
            assert_eq!(value.contains("; Secure"), secure);
            assert!(!value.contains("Domain="));
            let expired = cookie(None, secure);
            let expired = expired.to_str().unwrap();
            assert!(expired.starts_with(&format!("{name}=")));
            assert!(expired.contains("Max-Age=0"));
        }
    }
}
