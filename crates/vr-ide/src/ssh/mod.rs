//! SSH targets: the one validator every host text goes through, kept apart from the UI.
//!
//! What a user typed reaches ssh only as the words of a validated [`Target`]: an argv, never a
//! command string.

pub mod remote_recent;

/// Live ssh connections at most.
pub const MAX_SESSIONS: usize = 16;

const USER_MAX: usize = 64;
const HOST_MAX: usize = 253;

/// Where a connection goes: `[user@]host[:port]`, `[user@][v6]:port` or
/// `ssh://[user@]host[:port]`, validated (SEC-S1, SEC-2).
/// Every target (typed, a config alias, a line of the recent file) is made by [`Target::parse`]
/// and nothing else, so text that could be read as an option, a token or a second word never
/// reaches ssh.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Target {
    user: Option<String>,
    /// A host name, or an IPv6 address without its brackets.
    host: String,
    v6: bool,
    port: Option<u16>,
    /// The text it was parsed from, which is also how it is shown.
    text: String,
}

impl Target {
    /// `None` for anything but ASCII `[user@]host[:port]` / `[user@][v6][:port]`, optionally
    /// after `ssh://` (the text is then what follows it): a leading `-` in any part,
    /// whitespace, control characters, `%`, `$`, `/`, `\`, quotes, a backtick, `;`, a second
    /// `@` and non-ASCII are all outside the allowed characters.
    pub fn parse(s: &str) -> Option<Target> {
        match s.strip_prefix("ssh://") {
            Some(rest) => Target::parse_plain(rest),
            None => Target::parse_plain(s),
        }
    }

    fn parse_plain(s: &str) -> Option<Target> {
        let (user, rest) = match s.split_once('@') {
            Some((user, rest)) => (Some(user), rest),
            None => (None, s),
        };
        if user.is_some_and(|u| !user_ok(u)) {
            return None;
        }
        let (host, v6, port) = if let Some(inner) = rest.strip_prefix('[') {
            let (addr, after) = inner.split_once(']')?;
            if !v6_ok(addr) {
                return None;
            }
            let port = match after {
                "" => None,
                _ => Some(after.strip_prefix(':')?),
            };
            (addr, true, port)
        } else {
            let (host, port) = match rest.split_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (rest, None),
            };
            if !host_name_ok(host) {
                return None;
            }
            (host, false, port)
        };
        let port = match port {
            None => None,
            Some(p) => {
                if p.is_empty()
                    || p.len() > 5
                    || p.starts_with('0')
                    || !p.bytes().all(|b| b.is_ascii_digit())
                {
                    return None;
                }
                Some(p.parse::<u16>().ok().filter(|&n| n > 0)?)
            }
        };
        Some(Target {
            user: user.map(str::to_string),
            host: host.to_string(),
            v6,
            port,
            text: s.to_string(),
        })
    }

    /// The validated text: what labels and the recent file show.
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// The words ssh gets for this target: `-p <port> [user@]host`.
    pub fn words(&self) -> Vec<String> {
        let host = match &self.user {
            Some(u) => format!("{u}@{}", self.host),
            None => self.host.clone(),
        };
        match self.port {
            Some(p) => vec!["-p".to_string(), p.to_string(), host],
            None => vec![host],
        }
    }

    /// Whether `self` and `other` name the same ssh destination however they were written
    /// (`ssh://bob@H` and `bob@h`, `h:22` and `h`): the same user, the host without regard to
    /// case, the same port (none is 22). Forget SSH target removes every record of it.
    pub fn same_place(&self, other: &Target) -> bool {
        self.user == other.user
            && self.v6 == other.v6
            && self.host.eq_ignore_ascii_case(&other.host)
            && self.port.unwrap_or(22) == other.port.unwrap_or(22)
    }
}

impl std::fmt::Display for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

/// The user rule of a [`Target`]: ASCII letters, digits, `.`, `_` and `-`, at most 64 bytes,
/// not empty and not starting with `-`.
pub fn user_ok(user: &str) -> bool {
    user.as_bytes().first().is_some_and(|&first| {
        user.len() <= USER_MAX
            && (first.is_ascii_alphanumeric() || first == b'.' || first == b'_')
            && user.bytes().all(name_byte)
    })
}

/// The host-name rule of a [`Target`] (an IPv6 address is [`v6_ok`]): ASCII letters, digits,
/// `.`, `_` and `-`, at most 253 bytes, starting with a letter or digit.
pub fn host_name_ok(host: &str) -> bool {
    host.as_bytes()
        .first()
        .is_some_and(|first| first.is_ascii_alphanumeric())
        && host.len() <= HOST_MAX
        && host.bytes().all(name_byte)
}

/// The IPv6 rule of a [`Target`], for the address written between the brackets: hex digits,
/// colons and dots only (a zone such as `%eth0` is refused with the rest), and a valid address.
pub fn v6_ok(addr: &str) -> bool {
    addr.bytes()
        .all(|b| b.is_ascii_hexdigit() || b == b':' || b == b'.')
        && addr.parse::<std::net::Ipv6Addr>().is_ok()
}

fn name_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')
}

#[cfg(test)]
mod tests;
