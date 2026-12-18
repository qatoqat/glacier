use async_channel::{Receiver, Sender};
use futures::{SinkExt, StreamExt};
use ruffle_core::socket::{ConnectionState, SocketAction, SocketHandle};
use std::time::Duration;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;

type Stream = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Opens the WebSocket over a connection that races the host's addresses (`crate::net`), so a
/// dead IPv6 address can't stall it the way `connect_async`'s one-by-one tries do.
/// Also returns the watch on its round trips (`crate::traffic`), for as long as it is kept.
async fn open(url: &str) -> Result<(Stream, Option<crate::traffic::Watch>), String> {
    let request = url.into_client_request().map_err(|e| e.to_string())?;
    let uri = request.uri();
    let host = uri.host().ok_or("no host in the address")?.to_owned();
    let port = uri.port_u16().unwrap_or(if uri.scheme_str() == Some("wss") { 443 } else { 80 });
    let tcp = crate::net::connect(&host, port).await.map_err(|e| e.to_string())?;
    let _ = tcp.set_nodelay(true);
    let watch = crate::traffic::watch(&tcp);
    let (stream, _) = tokio_tungstenite::client_async_tls(request, tcp).await.map_err(|e| e.to_string())?;
    Ok((stream, watch))
}

/// Carries a movie's TCP socket over a WebSocket proxy, the way Ruffle's web `socketProxy` does.
pub async fn bridge(
    url: String,
    timeout: Duration,
    handle: SocketHandle,
    receiver: Receiver<Vec<u8>>,
    sender: Sender<SocketAction>,
) {
    let connect = tokio::time::timeout(timeout, open(&url)).await;
    let (stream, _watch) = match connect {
        Ok(Ok(open)) => open,
        Ok(Err(e)) => {
            tracing::warn!("WebSocket {url}: {e}");
            let _ = sender.send(SocketAction::Connect(handle, ConnectionState::Failed)).await;
            return;
        }
        Err(_) => {
            tracing::warn!("WebSocket {url}: timed out");
            let _ = sender.send(SocketAction::Connect(handle, ConnectionState::TimedOut)).await;
            return;
        }
    };
    if sender.send(SocketAction::Connect(handle, ConnectionState::Connected)).await.is_err() {
        return;
    }
    let (mut write, mut read) = stream.split();

    let incoming = async {
        while let Some(message) = read.next().await {
            let data = match message {
                Ok(Message::Binary(data)) => data.to_vec(),
                Ok(Message::Text(text)) => text.as_bytes().to_vec(),
                Ok(Message::Close(_)) | Err(_) => break,
                Ok(_) => continue,
            };
            // RUST_LOG=glacier::websocket=trace shows the game's packets.
            tracing::trace!("{url} <- {}", String::from_utf8_lossy(&data));
            crate::traffic::received(data.len());
            if sender.send(SocketAction::Data(handle, data)).await.is_err() {
                return;
            }
        }
        let _ = sender.send(SocketAction::Close(handle)).await;
    };
    let outgoing = async {
        while let Ok(data) = receiver.recv().await {
            crate::traffic::sent(data.len());
            if write.send(Message::Binary(data.into())).await.is_err() {
                // The movie hears of it: the reading side, dropped with this, may not.
                let _ = sender.send(SocketAction::Close(handle)).await;
                return;
            }
        }
        let _ = write.close().await;
    };
    futures::future::select(Box::pin(incoming), Box::pin(outgoing)).await;
}

/// A movie's plain TCP socket, connected as the WebSocket ones are (`crate::net`: racing the host's
/// addresses of the family chosen) and counted for the stats (`crate::traffic`).
pub async fn tcp(
    host: String,
    port: u16,
    timeout: Duration,
    handle: SocketHandle,
    receiver: Receiver<Vec<u8>>,
    sender: Sender<SocketAction>,
) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let stream = match tokio::time::timeout(timeout, crate::net::connect(&host, port)).await {
        Ok(Ok(stream)) => stream,
        Ok(Err(e)) => {
            tracing::warn!("Socket {host}:{port}: {e}");
            let _ = sender.send(SocketAction::Connect(handle, ConnectionState::Failed)).await;
            return;
        }
        Err(_) => {
            tracing::warn!("Socket {host}:{port}: timed out");
            let _ = sender.send(SocketAction::Connect(handle, ConnectionState::TimedOut)).await;
            return;
        }
    };
    let _ = stream.set_nodelay(true);
    let _watch = crate::traffic::watch(&stream);
    if sender.send(SocketAction::Connect(handle, ConnectionState::Connected)).await.is_err() {
        return;
    }
    let (mut read, mut write) = stream.into_split();
    let incoming = async {
        let mut buffer = vec![0u8; 16 * 1024];
        loop {
            match read.read(&mut buffer).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    tracing::trace!("{host}:{port} <- {}", String::from_utf8_lossy(&buffer[..n]));
                    crate::traffic::received(n);
                    if sender.send(SocketAction::Data(handle, buffer[..n].to_vec())).await.is_err() {
                        return;
                    }
                }
            }
        }
        let _ = sender.send(SocketAction::Close(handle)).await;
    };
    let outgoing = async {
        while let Ok(data) = receiver.recv().await {
            crate::traffic::sent(data.len());
            if write.write_all(&data).await.is_err() {
                // The movie hears of it: the reading side, dropped with this, may not.
                let _ = sender.send(SocketAction::Close(handle)).await;
                return;
            }
        }
        let _ = write.shutdown().await;
    };
    futures::future::select(Box::pin(incoming), Box::pin(outgoing)).await;
}
