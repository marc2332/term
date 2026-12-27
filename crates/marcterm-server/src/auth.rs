use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rand::{RngCore, rngs::OsRng};
use tokio::sync::Mutex;

use crate::keys::{ApiKey, ApiKeys};

const TOKEN_LIFETIME: Duration = Duration::from_secs(12 * 60 * 60);
const CLIENT_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, PartialEq)]
pub enum LoginError {
    RateLimited,
    ClientLimit,
    InvalidKey,
    Unavailable(String),
}

impl std::fmt::Display for LoginError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RateLimited => formatter.write_str("Too many login attempts, wait one minute"),
            Self::ClientLimit => formatter.write_str("Too many authenticated clients"),
            Self::InvalidKey => formatter.write_str("Invalid API key"),
            Self::Unavailable(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for LoginError {}

pub struct Auth {
    keys: ApiKeys,
    state: Mutex<AuthState>,
}

#[derive(Default)]
struct AuthState {
    keys: Vec<ApiKey>,
    tokens: HashMap<String, ClientActivity>,
    attempts: VecDeque<Instant>,
    refreshed_at: Option<Instant>,
}

struct ClientActivity {
    key_id: String,
    expires: Instant,
    last_seen: Instant,
}

pub fn random_id() -> String {
    let mut bytes = [0_u8; 32];
    OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

impl Auth {
    pub fn new(directory: PathBuf) -> Self {
        Self {
            keys: ApiKeys::new(directory),
            state: Mutex::new(AuthState::default()),
        }
    }

    async fn refresh_state(&self, state: &mut AuthState) -> Result<(), String> {
        let refresh_started = Instant::now();
        state.refreshed_at = None;
        state.keys = self.keys.read_async().await?;
        state.refreshed_at = Some(refresh_started);
        let now = Instant::now();
        state.tokens.retain(|_, activity| {
            activity.expires > now && state.keys.iter().any(|key| key.info.id == activity.key_id)
        });
        Ok(())
    }

    fn check_attempt(state: &mut AuthState) -> Result<(), LoginError> {
        let now = Instant::now();
        state
            .attempts
            .retain(|attempt| now.duration_since(*attempt) < Duration::from_secs(60));
        if state.attempts.len() >= 10 {
            return Err(LoginError::RateLimited);
        }
        state.attempts.push_back(now);
        Ok(())
    }

    fn issue_token(state: &mut AuthState, key_id: String) -> Result<String, LoginError> {
        if state.tokens.len() >= 128 {
            return Err(LoginError::ClientLimit);
        }
        let token = random_id();
        let now = Instant::now();
        state.tokens.insert(
            token.clone(),
            ClientActivity {
                key_id,
                expires: now + TOKEN_LIFETIME,
                last_seen: now,
            },
        );
        Ok(token)
    }

    pub async fn login_api_key(&self, secret: &str) -> Result<String, LoginError> {
        let mut state = self.state.lock().await;
        Self::check_attempt(&mut state)?;
        self.refresh_state(&mut state)
            .await
            .map_err(LoginError::Unavailable)?;
        let key = ApiKeys::find(&state.keys, secret).ok_or(LoginError::InvalidKey)?;
        let id = key.info.id.clone();
        Self::issue_token(&mut state, id)
    }

    pub async fn valid(&self, token: &str) -> bool {
        let requested_at = Instant::now();
        let mut state = self.state.lock().await;
        // Overlapping checks share a key refresh started after they were requested.
        if !state
            .refreshed_at
            .is_some_and(|refreshed| refreshed >= requested_at)
            && self.refresh_state(&mut state).await.is_err()
        {
            return false;
        }
        if let Some(activity) = state.tokens.get_mut(token) {
            let now = Instant::now();
            if activity.expires <= now {
                return false;
            }
            activity.last_seen = now;
            true
        } else {
            false
        }
    }

    pub async fn connected_clients(&self) -> usize {
        let mut state = self.state.lock().await;
        if self.refresh_state(&mut state).await.is_err() {
            return 0;
        }
        let now = Instant::now();
        state
            .tokens
            .values()
            .filter(|activity| now.duration_since(activity.last_seen) < CLIENT_IDLE_TIMEOUT)
            .count()
    }

    pub fn data_directory(&self) -> &Path {
        self.keys.directory()
    }

    pub async fn logout(&self, token: &str) {
        self.state.lock().await.tokens.remove(token);
    }
}
