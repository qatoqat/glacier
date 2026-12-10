use futures::{SinkExt, StreamExt};
use seaweed_core::socket::{ConnectError, SocketEvent};
use seaweed_embed::net::{Link, Outgoing};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

/// Carries a movie's TCP socket over a WebSocket proxy, the way Ruffle's web `socketProxy` does.
pub async fn bridge(url: String, timeout: Duration, link: Link, outgoing: async_channel::Receiver<Outgoing>) {
    let connect = tokio::time::timeout(timeout, tokio_tungstenite::connect_async(url.as_str())).await;
    let stream = match connect {
        Ok(Ok((stream, _))) => stream,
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
            link.report(SocketEvent::Data(data));
        }
        link.report(SocketEvent::Closed);
    };
    let sending = async {
        while let Ok(o) = outgoing.recv().await {
            let Outgoing::Data(data) = o else { break };
            if write.send(Message::Binary(data.into())).await.is_err() {
                break;
            }
        }
        let _ = write.close().await;
    };
    futures::future::select(Box::pin(incoming), Box::pin(sending)).await;
}
