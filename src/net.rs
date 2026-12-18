//! TCP connections that survive a host's dead address.
//!
//! A host may list an address that never answers: in December 2026 `server.cpzero.net` gained an
//! IPv6 address that accepts no connections, while its IPv4 one works. Trying the addresses one by
//! one (as `TcpStream::connect` with a host name does) waits out the dead one first, and the game's
//! socket times out. Browsers race them ("Happy Eyeballs", RFC 8305), and so do we: the first
//! address starts at once, each next one a moment later (or as soon as an earlier one fails), and
//! the first connection made wins.

use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::task::JoinSet;

/// How long an attempt runs alone before the next address joins the race (RFC 8305 suggests 250 ms).
const STAGGER: Duration = Duration::from_millis(250);

/// Which addresses to use: both families (racing them), or only IPv4 or IPv6 (Settings > General).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Family {
    Any,
    V4,
    V6,
}

static FAMILY: AtomicU8 = AtomicU8::new(0);

impl Family {
    /// From the setting's value; anything else is `Any`.
    pub fn named(name: &str) -> Self {
        match name {
            "ipv4" => Self::V4,
            "ipv6" => Self::V6,
            _ => Self::Any,
        }
    }

    pub fn now() -> Self {
        match FAMILY.load(Ordering::Relaxed) {
            1 => Self::V4,
            2 => Self::V6,
            _ => Self::Any,
        }
    }

    /// Takes effect for every connection made after.
    pub fn choose(self) {
        FAMILY.store(self as u8, Ordering::Relaxed);
    }

    pub fn allows(self, address: &SocketAddr) -> bool {
        match self {
            Self::Any => true,
            Self::V4 => address.is_ipv4(),
            Self::V6 => address.is_ipv6(),
        }
    }

    /// The addresses of the family chosen; an error if none is left.
    pub fn filter(self, addresses: Vec<SocketAddr>) -> io::Result<Vec<SocketAddr>> {
        let had_any = !addresses.is_empty();
        let kept: Vec<_> = addresses.into_iter().filter(|a| self.allows(a)).collect();
        if kept.is_empty() && had_any {
            let family = if self == Self::V4 { "IPv4" } else { "IPv6" };
            return Err(io::Error::new(io::ErrorKind::NotFound, format!("the host has no {family} address")));
        }
        Ok(kept)
    }
}

/// Name lookups for HTTP (reqwest's clients, ours and Ruffle's) that keep the family chosen.
pub struct Resolver;

impl reqwest::dns::Resolve for Resolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let addresses = tokio::net::lookup_host((host.as_str(), 0)).await?.collect();
            let kept = Family::now().filter(addresses)?;
            Ok(Box::new(kept.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// Connects to `host:port`, racing its addresses. `host` may be a name or an IP (IPv6 with or
/// without brackets). The caller bounds the whole thing with its own timeout.
pub async fn connect(host: &str, port: u16) -> io::Result<TcpStream> {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let addresses = tokio::net::lookup_host((host, port)).await?.collect::<Vec<_>>();
    race(addresses).await
}

/// Alternates the families (keeping the resolver's order within each), the first family first,
/// so a dead family costs at most one stagger step.
fn interleave(addresses: Vec<SocketAddr>) -> Vec<SocketAddr> {
    let Some(first) = addresses.first() else { return addresses };
    let first_v6 = first.is_ipv6();
    let (mut a, mut b): (Vec<_>, Vec<_>) = addresses.into_iter().partition(|a| a.is_ipv6() == first_v6);
    a.reverse();
    b.reverse();
    let mut out = Vec::with_capacity(a.len() + b.len());
    while !a.is_empty() || !b.is_empty() {
        out.extend(a.pop());
        out.extend(b.pop());
    }
    out
}

/// Races the addresses of the family chosen (`Family::now`; both interleaved) and returns the
/// first connection made.
pub async fn race(addresses: Vec<SocketAddr>) -> io::Result<TcpStream> {
    let mut pending = interleave(Family::now().filter(addresses)?).into_iter();
    let mut attempts = JoinSet::new();
    let mut last_error = io::Error::new(io::ErrorKind::NotFound, "the host has no addresses");
    loop {
        if let Some(address) = pending.next() {
            attempts.spawn(TcpStream::connect(address));
        } else if attempts.is_empty() {
            return Err(last_error);
        }
        // Wait for an attempt to finish, or (while addresses are left) for the stagger step.
        let more = pending.len() > 0;
        let finished = tokio::select! {
            done = attempts.join_next(), if !attempts.is_empty() => done,
            _ = tokio::time::sleep(STAGGER), if more => None,
        };
        match finished {
            Some(Ok(Ok(stream))) => return Ok(stream), // dropping `attempts` aborts the others
            Some(Ok(Err(e))) => {
                last_error = e;
                // A failure lets the next address start at once, before the stagger runs out.
                if let Some(address) = pending.next() {
                    attempts.spawn(TcpStream::connect(address));
                }
            }
            Some(Err(e)) => last_error = io::Error::other(e),
            None => {}
        }
        // With nothing left to start, wait out the attempts still running.
        if pending.len() == 0 {
            while let Some(done) = attempts.join_next().await {
                match done {
                    Ok(Ok(stream)) => return Ok(stream),
                    Ok(Err(e)) => last_error = e,
                    Err(e) => last_error = io::Error::other(e),
                }
            }
            return Err(last_error);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn interleaves_families_first_family_first() {
        let v6 = |n: u16| SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, n], 1));
        let v4 = |n: u8| SocketAddr::from(([10, 0, 0, n], 1));
        assert_eq!(interleave(vec![v6(1), v6(2), v4(1)]), vec![v6(1), v4(1), v6(2)]);
        assert_eq!(interleave(vec![v4(1), v4(2), v6(1), v6(2)]), vec![v4(1), v6(1), v4(2), v6(2)]);
        assert_eq!(interleave(vec![]), vec![]);
    }

    /// The CPZero case: the first address never answers (a blackholed IPv6), the second works.
    /// 192.0.2.1 (TEST-NET-1, never routed) stands in for the dead address.
    #[test]
    fn a_family_keeps_its_own_addresses() {
        let v6 = SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], 1));
        let v4 = SocketAddr::from(([10, 0, 0, 1], 1));
        assert_eq!(Family::Any.filter(vec![v6, v4]).unwrap(), vec![v6, v4]);
        assert_eq!(Family::V4.filter(vec![v6, v4]).unwrap(), vec![v4]);
        assert_eq!(Family::V6.filter(vec![v6, v4]).unwrap(), vec![v6]);
        let error = Family::V6.filter(vec![v4]).unwrap_err();
        assert_eq!(error.to_string(), "the host has no IPv6 address");
        assert_eq!(Family::named("ipv4"), Family::V4);
        assert_eq!(Family::named("ipv6"), Family::V6);
        assert_eq!(Family::named("auto"), Family::Any);
        assert_eq!(Family::named("nonsense"), Family::Any);
    }

    #[tokio::test]
    async fn dead_first_address_does_not_block_a_live_one() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let live = listener.local_addr().unwrap();
        let dead = SocketAddr::from(([192, 0, 2, 1], live.port()));
        let start = Instant::now();
        let stream = tokio::time::timeout(Duration::from_secs(5), race(vec![dead, live])).await;
        let stream = stream.expect("raced past the dead address").expect("connected");
        assert_eq!(stream.peer_addr().unwrap(), live);
        assert!(start.elapsed() < Duration::from_secs(2), "took {:?}", start.elapsed());
    }

    #[tokio::test]
    async fn refused_addresses_report_an_error() {
        // Bind then drop: the port is closed, so the connection is refused at once.
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let closed = SocketAddr::from(([127, 0, 0, 1], port));
        let result = tokio::time::timeout(Duration::from_secs(5), race(vec![closed, closed])).await.expect("finished");
        assert!(result.is_err());
    }
}
