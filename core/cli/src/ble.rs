//! Talks to the real adapter over Bluetooth Low Energy from a Mac.
//!
//! This lives in the command-line tool, not in the core, because the iPhone app will use Apple's
//! CoreBluetooth directly. It only moves text: the allowlist check happens before, in `Session`.

use btleplug::api::bleuuid::uuid_from_u16;
use btleplug::api::{
    Central, CentralState, Characteristic, Manager as _, Peripheral as _, ScanFilter,
    ValueNotification, WriteType,
};
use btleplug::platform::{Adapter, Manager, Peripheral};
use futures::{Stream, StreamExt};
use std::pin::Pin;
use std::time::Duration;
use tokio::runtime::Runtime;
use tokio::time::{Instant, sleep, timeout};
use transport::{Transport, TransportError};

// Recorded from our Vgate adapter, see docs/SUPPORTED_PIDS.md.
const NAME: &str = "IOS-Vlink";
const SERVICE: u16 = 0x18F0;
const REPLIES: u16 = 0x2AF0;
const COMMANDS: u16 = 0x2AF1;

const SCAN_LIMIT: Duration = Duration::from_secs(15);
const CONNECT_LIMIT: Duration = Duration::from_secs(15);
/// Finding the car's protocol can take several seconds.
const REPLY_LIMIT: Duration = Duration::from_secs(10);

type Replies = Pin<Box<dyn Stream<Item = ValueNotification> + Send>>;

pub struct BleTransport {
    runtime: Runtime,
    adapter: Peripheral,
    commands: Characteristic,
    replies: Replies,
    /// Set after any failure, so that a late reply is never taken for the answer to a later command.
    failed: bool,
}

impl BleTransport {
    pub fn connect() -> Result<Self, TransportError> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_time()
            .build()
            .map_err(TransportError::Io)?;
        let (adapter, commands, replies) = runtime.block_on(open())?;
        Ok(Self {
            runtime,
            adapter,
            commands,
            replies,
            failed: false,
        })
    }
}

impl Transport for BleTransport {
    fn request(&mut self, line: &str) -> Result<String, TransportError> {
        if self.failed {
            return Err(TransportError::Closed);
        }
        let exchange = async {
            let command = format!("{line}\r");
            self.adapter
                .write(&self.commands, command.as_bytes(), WriteType::WithResponse)
                .await
                .map_err(other)?;
            let mut reply = Vec::new();
            // A reply arrives in small pieces. The prompt marks its end.
            while let Some(piece) = self.replies.next().await {
                reply.extend(piece.value);
                if let Some(end) = reply.iter().position(|b| *b == b'>') {
                    return Ok(String::from_utf8_lossy(&reply[..end]).into_owned());
                }
            }
            Err(TransportError::Closed)
        };
        let result = self
            .runtime
            .block_on(async { timeout(REPLY_LIMIT, exchange).await })
            .unwrap_or(Err(TransportError::Timeout));
        self.failed = result.is_err();
        result
    }
}

impl Drop for BleTransport {
    fn drop(&mut self) {
        // The adapter accepts one connection at a time, so free it for other apps.
        let goodbye = async { timeout(Duration::from_secs(3), self.adapter.disconnect()).await };
        let _ = self.runtime.block_on(goodbye);
    }
}

async fn open() -> Result<(Peripheral, Characteristic, Replies), TransportError> {
    let bluetooth = Manager::new().await.map_err(other)?;
    let bluetooth = bluetooth.adapters().await.map_err(other)?;
    let bluetooth = bluetooth
        .into_iter()
        .next()
        .ok_or_else(|| other("this computer has no Bluetooth"))?;

    println!("Looking for {NAME}...");
    let adapter = find(&bluetooth).await?;
    adapter
        .connect_with_timeout(CONNECT_LIMIT)
        .await
        .map_err(other)?;
    match prepare(&adapter).await {
        Ok((commands, replies)) => Ok((adapter, commands, replies)),
        Err(e) => {
            let _ = adapter.disconnect().await;
            Err(e)
        }
    }
}

async fn find(bluetooth: &Adapter) -> Result<Peripheral, TransportError> {
    let filter = ScanFilter {
        services: vec![uuid_from_u16(SERVICE)],
    };
    bluetooth.start_scan(filter).await.map_err(other)?;
    let deadline = Instant::now() + SCAN_LIMIT;
    let mut found = None;
    while found.is_none() && Instant::now() < deadline {
        sleep(Duration::from_millis(250)).await;
        for device in bluetooth.peripherals().await.map_err(other)? {
            let properties = device.properties().await.map_err(other)?;
            if properties.and_then(|p| p.local_name).as_deref() == Some(NAME) {
                found = Some(device);
            }
        }
    }
    let _ = bluetooth.stop_scan().await;
    if let Some(device) = found {
        return Ok(device);
    }
    Err(other(match bluetooth.adapter_state().await {
        Ok(CentralState::PoweredOn) => {
            "adapter not found: check that it is plugged in, the ignition is on, and no phone app is connected to it"
        }
        _ => {
            "Bluetooth is not available: turn it on, and allow it for this terminal app in System Settings > Privacy & Security > Bluetooth"
        }
    }))
}

async fn prepare(adapter: &Peripheral) -> Result<(Characteristic, Replies), TransportError> {
    adapter
        .discover_services_with_timeout(CONNECT_LIMIT)
        .await
        .map_err(other)?;
    let characteristics = adapter.characteristics();
    let get = |id: u16| {
        let mut all = characteristics.iter();
        all.find(|c| c.service_uuid == uuid_from_u16(SERVICE) && c.uuid == uuid_from_u16(id))
            .cloned()
            .ok_or_else(|| other(format!("the adapter has no characteristic {id:04X}")))
    };
    let (commands, replies) = (get(COMMANDS)?, get(REPLIES)?);
    // Listen before subscribing so that nothing is missed.
    let stream = adapter.notifications().await.map_err(other)?;
    adapter.subscribe(&replies).await.map_err(other)?;
    let stream = stream.filter(move |n| std::future::ready(n.uuid == replies.uuid));
    Ok((commands, Box::pin(stream)))
}

fn other(e: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> TransportError {
    TransportError::Io(std::io::Error::other(e))
}
