// Every failure names the method and carries the server's own words, so a
// protocol change can be traced and re-derived from a fresh web bundle.
use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// The saved login is missing or no longer accepted.
    Auth,
    /// The server answered with this status.
    Status(u16),
    /// The personal VM is asleep or restarting; retrying helps.
    Unavailable,
    Timeout,
    /// Anything else: network, handshake, framing, bad arguments.
    Failed,
}

#[derive(Debug, Clone)]
pub struct Error {
    pub method: String,
    pub kind: Kind,
    pub detail: String,
}

impl Kind {
    /// A failure that may heal on its own: the Muse computer asleep,
    /// restarting, or briefly unreachable. Retrying — on a fresh connection —
    /// is the right answer, not showing the raw failure.
    pub fn is_transient(&self) -> bool {
        matches!(self, Kind::Unavailable | Kind::Timeout | Kind::Status(502..=504))
    }
}

impl Error {
    pub fn new(method: &str, kind: Kind, detail: impl Into<String>) -> Self {
        let mut detail: String = detail.into();
        if detail.chars().count() > 500 {
            detail = detail.chars().take(500).collect();
        }
        Error { method: method.to_string(), kind, detail }
    }

    pub fn failed(method: &str, detail: impl fmt::Display) -> Self {
        Self::new(method, Kind::Failed, detail.to_string())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            Kind::Status(code) => write!(f, "{} failed (HTTP {code}): {}", self.method, self.detail),
            _ => write!(f, "{} failed: {}", self.method, self.detail),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transient_means_the_computer_may_come_back() {
        assert!(Kind::Status(502).is_transient());
        assert!(Kind::Status(503).is_transient());
        assert!(Kind::Status(504).is_transient());
        assert!(Kind::Unavailable.is_transient());
        assert!(Kind::Timeout.is_transient());
        assert!(!Kind::Status(404).is_transient());
        assert!(!Kind::Status(409).is_transient());
        assert!(!Kind::Auth.is_transient());
        assert!(!Kind::Failed.is_transient());
    }
}
