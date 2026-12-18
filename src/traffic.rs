//! The game server's line in the detailed stats: how long a round trip to it takes, and how much
//! the game sends and receives. The round trip is the kernel's own measure (smoothed RTT) of the
//! game's open connection: no extra packets are sent for it.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Instant;

static SENT: AtomicU64 = AtomicU64::new(0);
static RECEIVED: AtomicU64 = AtomicU64::new(0);

/// Bytes the game sent to, or received from, its servers.
pub fn sent(bytes: usize) {
    SENT.fetch_add(bytes as u64, Ordering::Relaxed);
}

pub fn received(bytes: usize) {
    RECEIVED.fetch_add(bytes as u64, Ordering::Relaxed);
}

#[cfg(unix)]
type Probe = std::os::fd::OwnedFd;
#[cfg(windows)]
type Probe = std::os::windows::io::OwnedSocket;

/// The game's open connections, newest last: a copy of each one's socket, to ask the kernel about.
static OPEN: Mutex<Vec<(u64, Probe)>> = Mutex::new(Vec::new());

/// Watches a connection for its round trips while this lives.
pub struct Watch(u64);

impl Drop for Watch {
    fn drop(&mut self) {
        OPEN.lock().expect("traffic lock").retain(|(id, _)| *id != self.0);
    }
}

/// Starts watching a connection; none where the socket can't be copied.
pub fn watch(stream: &tokio::net::TcpStream) -> Option<Watch> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    #[cfg(unix)]
    let probe = std::os::fd::AsFd::as_fd(stream).try_clone_to_owned().ok()?;
    #[cfg(windows)]
    let probe = std::os::windows::io::AsSocket::as_socket(stream).try_clone_to_owned().ok()?;
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    OPEN.lock().expect("traffic lock").push((id, probe));
    Some(Watch(id))
}

/// The smoothed round trip of the newest open connection, in ms: `Err` when none is open, `Ok(None)`
/// when the system doesn't tell.
fn round_trip() -> Result<Option<f64>, ()> {
    let open = OPEN.lock().expect("traffic lock");
    let (_, probe) = open.last().ok_or(())?;
    Ok(rtt_us(probe).map(|us| f64::from(us) / 1000.0))
}

/// `struct tcp_info`'s `tcpi_rtt` (µs): after 8 one-byte fields and 15 four-byte ones. libc has
/// the struct only for some Linux C libraries (not Android's), and only this field is needed.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn rtt_us(probe: &Probe) -> Option<u32> {
    use std::os::fd::AsRawFd;
    const RTT: usize = 8 + 15 * 4;
    let mut info = [0u32; 26];
    let mut length = std::mem::size_of_val(&info) as libc::socklen_t;
    // SAFETY: the buffer is as long as `length` says, and the socket is open while `probe` lives.
    let result = unsafe {
        libc::getsockopt(probe.as_raw_fd(), libc::IPPROTO_TCP, libc::TCP_INFO, info.as_mut_ptr().cast(), &mut length)
    };
    (result == 0 && length as usize >= RTT + 4).then(|| info[RTT / 4])
}

#[cfg(windows)]
fn rtt_us(probe: &Probe) -> Option<u32> {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{WSAIoctl, SIO_TCP_INFO, TCP_INFO_v0};
    let version: u32 = 0;
    let mut info = TCP_INFO_v0::default();
    let mut returned = 0u32;
    // SAFETY: both buffers are as long as given, and the socket is open while `probe` lives.
    let result = unsafe {
        WSAIoctl(
            probe.as_raw_socket() as _,
            SIO_TCP_INFO,
            (&raw const version).cast(),
            4,
            (&raw mut info).cast(),
            std::mem::size_of::<TCP_INFO_v0>() as u32,
            &mut returned,
            std::ptr::null_mut(),
            None,
        )
    };
    (result == 0).then_some(info.RttUs)
}

#[cfg(not(any(target_os = "linux", target_os = "android", windows)))]
fn rtt_us(_: &Probe) -> Option<u32> {
    None
}

/// The stats line: the round trip, and bytes per second each way since it was last made (about a
/// second ago while the stats show; after a longer gap, the counts start again).
pub fn line() -> String {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let now = Instant::now();
    let seconds = LAST.lock().expect("traffic lock").replace(now).map_or(0.0, |last| (now - last).as_secs_f64());
    let (up, down) = (SENT.swap(0, Ordering::Relaxed), RECEIVED.swap(0, Ordering::Relaxed));
    let fresh = seconds > 0.0 && seconds < 3.0;
    let rate = |bytes: u64| if fresh { rate(bytes as f64 / seconds) } else { "…".to_owned() };
    let trip = match round_trip() {
        Err(()) => return "server: not connected".to_owned(),
        Ok(Some(ms)) => format!("{ms:.0} ms"),
        Ok(None) => "? ms".to_owned(),
    };
    format!("server {trip}, up {}, down {}", rate(up), rate(down))
}

fn rate(per_second: f64) -> String {
    match per_second {
        b if b < 1000.0 => format!("{b:.0} B/s"),
        b if b < 1e6 => format!("{:.1} KB/s", b / 1e3),
        b => format!("{:.1} MB/s", b / 1e6),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_read_in_sensible_units() {
        assert_eq!(rate(0.0), "0 B/s");
        assert_eq!(rate(420.0), "420 B/s");
        assert_eq!(rate(2100.0), "2.1 KB/s");
        assert_eq!(rate(3_400_000.0), "3.4 MB/s");
    }

    /// A loopback connection is watched while its `Watch` lives, and the kernel tells its round trip.
    #[tokio::test]
    async fn watches_a_connection_while_it_is_open() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let stream = tokio::net::TcpStream::connect(listener.local_addr().unwrap()).await.unwrap();
        let _accepted = listener.accept().await.unwrap();
        let watch = watch(&stream).expect("watched");
        let trip = round_trip().expect("open");
        #[cfg(any(target_os = "linux", target_os = "android", windows))]
        assert!(trip.is_some_and(|ms| ms < 1000.0), "{trip:?}");
        drop(watch);
        assert!(round_trip().is_err(), "still watched after the end");
    }
}
