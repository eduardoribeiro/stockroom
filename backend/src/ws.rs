use axum::{
    extract::{ws::{Message, WebSocket, WebSocketUpgrade}, Query, State},
    response::Response,
};
use serde::Deserialize;
use tokio::sync::broadcast::error::RecvError;

use crate::{adapters::CockpitEvent, state::AppState};

#[derive(Deserialize)]
pub struct WsQuery { pub machine_id: Option<String> }

/// `GET /ws/cockpit[?machine_id=...]` — streams [`CockpitEvent`] JSON text frames.
/// Sends the latest known state of each event kind first, then live events.
pub async fn cockpit(ws: WebSocketUpgrade, State(st): State<AppState>, Query(q): Query<WsQuery>) -> Response {
    ws.on_upgrade(move |socket| handle(socket, st, q.machine_id))
}

async fn handle(mut socket: WebSocket, st: AppState, filter: Option<String>) {
    // Subscribe before snapshotting so no event is missed between the two.
    let mut rx = st.adapters.sink.subscribe();
    for ev in st.adapters.sink.snapshot(filter.as_deref()) {
        if send(&mut socket, &ev).await.is_err() { return; }
    }
    loop {
        tokio::select! {
            ev = rx.recv() => match ev {
                Ok(ev) => {
                    if filter.as_deref().is_some_and(|m| m != ev.machine_id()) { continue; }
                    if send(&mut socket, &ev).await.is_err() { return; }
                }
                Err(RecvError::Lagged(n)) => {
                    tracing::debug!("cockpit ws lagged by {n}; resending snapshot");
                    for ev in st.adapters.sink.snapshot(filter.as_deref()) {
                        if send(&mut socket, &ev).await.is_err() { return; }
                    }
                }
                Err(RecvError::Closed) => return,
            },
            msg = socket.recv() => match msg {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return,
                _ => {} // ignore client messages (pings are answered by axum)
            },
        }
    }
}

async fn send(socket: &mut WebSocket, ev: &CockpitEvent) -> Result<(), axum::Error> {
    socket.send(Message::Text(serde_json::to_string(ev).unwrap().into())).await
}
