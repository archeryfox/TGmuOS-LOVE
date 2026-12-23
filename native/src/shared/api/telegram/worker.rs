use super::{TdClient, TelegramConfig};
use crate::shared::system::debug;
use serde_json::Value;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

#[derive(Debug, Clone)]
pub enum TdEvent {
    Ready,
    Response(Value),
    Error(String),
}

#[derive(Debug)]
pub struct WorkerHandle {
    tx: Sender<String>,
    rx: Receiver<TdEvent>,
    thread: Option<JoinHandle<()>>,
}

impl WorkerHandle {
    pub fn start(config: &TelegramConfig, library_path: String) -> Result<Self, String> {
        let (command_tx, command_rx) = mpsc::channel::<String>();
        let (event_tx, event_rx) = mpsc::channel::<TdEvent>();

        let config = config.clone();
        let thread = thread::Builder::new()
            .name("tdlib-worker".to_owned())
            .spawn(move || worker_loop(config, library_path, command_rx, event_tx))
            .map_err(|error| error.to_string())?;

        Ok(Self {
            tx: command_tx,
            rx: event_rx,
            thread: Some(thread),
        })
    }

    pub fn send(&self, request: Value) -> Result<(), String> {
        let kind = request["@type"].as_str().unwrap_or("unknown");
        debug::log(format!("TX {kind}"));
        self.tx
            .send(request.to_string())
            .map_err(|_| "TDLib worker stopped".to_owned())
    }

    pub fn poll(&self) -> Vec<TdEvent> {
        let mut events = Vec::new();
        while let Ok(event) = self.rx.try_recv() {
            events.push(event);
        }
        events
    }
}

impl Drop for WorkerHandle {
    fn drop(&mut self) {
        let _ = self.tx.send("{\"@type\":\"close\"}".to_owned());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn worker_loop(
    _config: TelegramConfig,
    library_path: String,
    commands: Receiver<String>,
    events: Sender<TdEvent>,
) {
    let client = match TdClient::open(&library_path) {
        Ok(client) => client,
        Err(error) => {
            debug::log(format!("ERROR TDLib load: {error}"));
            let _ = events.send(TdEvent::Error(error));
            return;
        }
    };
    debug::log("TDLib worker ready");
    let _ = events.send(TdEvent::Ready);

    loop {
        while let Ok(request) = commands.try_recv() {
            if let Err(error) = client.send(&request) {
                debug::log(format!("ERROR TDLib send: {error}"));
                let _ = events.send(TdEvent::Error(error));
            }
            if request.contains("\"@type\":\"close\"") {
                debug::log("ACTION close requested; waiting for authorizationStateClosed");
            }
        }
        if let Some(response) = client.receive(0.05) {
            match serde_json::from_str::<Value>(&response) {
                Ok(value) => {
                    let kind = value["@type"].as_str().unwrap_or("unknown");
                    if kind == "updateAuthorizationState" {
                        let state = value["authorization_state"]["@type"]
                            .as_str()
                            .unwrap_or("authorizationStateUnknown");
                        debug::log(format!("RX authorization {state}"));
                        if state == "authorizationStateClosed" {
                            debug::log("TDLib authorization closed; worker exiting");
                            let _ = events.send(TdEvent::Response(value));
                            break;
                        }
                    } else if kind != "updateOption"
                        && kind != "updateGroupCallMessageLevels"
                        && kind != "updateAnimationSearchParameters"
                        && kind != "updateTrustedMiniAppBots"
                        && kind != "updateAllowedBotUsernamePremiumSuffixes"
                        && kind != "updateFileDownloads"
                        && kind != "updateConnectionState"
                        && kind != "updateDefaultBackground"
                    {
                        debug::log(format!("RX {kind}"));
                    }
                    let _ = events.send(TdEvent::Response(value));
                }
                Err(error) => {
                    debug::log(format!("ERROR invalid TDLib response: {error}"));
                    let _ = events.send(TdEvent::Error(error.to_string()));
                }
            }
        }
    }
}
