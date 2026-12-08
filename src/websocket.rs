use async_channel::{Receiver, Sender};
use futures::{SinkExt, StreamExt};
use ruffle_core::socket::{ConnectionState, SocketAction, SocketHandle};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

/// Carries a movie's TCP socket over a WebSocket proxy, the way Ruffle's web `socketProxy` does.
pub async fn bridge(
    url: String,
    timeout: Duration,
    handle: SocketHandle,
    receiver: Receiver<Vec<u8>>,
    sender: Sender<SocketAction>,
) {
    let connect = tokio::time::timeout(timeout, tokio_tungstenite::connect_async(url.as_str())).await;
    let stream = match connect {
        Ok(Ok((stream, _))) => stream,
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
            if sender.send(SocketAction::Data(handle, data)).await.is_err() {
                return;
            }
        }
        let _ = sender.send(SocketAction::Close(handle)).await;
    };
    let outgoing = async {
        while let Ok(data) = receiver.recv().await {
            if write.send(Message::Binary(data.into())).await.is_err() {
                break;
            }
        }
        let _ = write.close().await;
    };
    futures::future::select(Box::pin(incoming), Box::pin(outgoing)).await;
}
