use futures::{SinkExt, StreamExt};
use seaweed_core::socket::{ConnectError, SocketEvent};
use seaweed_embed::net::{Link, Outgoing};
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
pub async fn bridge(url: String, timeout: Duration, link: Link, outgoing: async_channel::Receiver<Outgoing>) {
    let connect = tokio::time::timeout(timeout, open(&url)).await;
    let (stream, _watch) = match connect {
        Ok(Ok(open)) => open,
        Ok(Err(e)) => {
            tracing::warn!("WebSocket {url}: {e}");
            return link.report(SocketEvent::Error(ConnectError::Failed));
        }
        Err(_) => {
            tracing::warn!("WebSocket {url}: timed out");
            return link.report(SocketEvent::Error(ConnectError::TimedOut));
        }
    };
    link.report(SocketEvent::Connected);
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
            link.report(SocketEvent::Data(data));
        }
        link.report(SocketEvent::Closed);
    };
    let sending = async {
        while let Ok(o) = outgoing.recv().await {
            let Outgoing::Data(data) = o else { break };
            crate::traffic::sent(data.len());
            if write.send(Message::Binary(data.into())).await.is_err() {
                // The movie hears of it: the reading side, dropped with this, may not.
                return link.report(SocketEvent::Closed);
            }
        }
        let _ = write.close().await;
    };
    futures::future::select(Box::pin(incoming), Box::pin(sending)).await;
}
