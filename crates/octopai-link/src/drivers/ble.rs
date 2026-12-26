//! Bluetooth LE. Not yet tested on hardware; see `docs/RADIO_LINKS.md` for the manual test.
//!
//! One side is the *central*: it scans for the service below and connects. The other is the
//! *peripheral*: it advertises the service. [`Central`] works wherever `btleplug` does (Linux,
//! macOS, Windows); `Peripheral` needs Linux with BlueZ.
//!
//! Packets go to the peripheral as writes without response, and back as notifications. Pairing
//! is not used, because the messages inside are encrypted and authenticated already.

use crate::link::{BoxFuture, Link, LinkProfile, Packet};
use crate::packet::MIN_PACKET_BYTES;
use btleplug::api::{
    Central as _, CentralEvent, Characteristic, Manager as _, Peripheral as _, ScanFilter,
    WriteType,
};
use btleplug::platform::{Adapter, Manager, Peripheral as Device, PeripheralId};
use futures_util::StreamExt;
use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::task::AbortHandle;
use tokio::time::{sleep, timeout};
use uuid::Uuid;

/// The service that peripherals advertise.
pub const SERVICE: Uuid = Uuid::from_u128(0x64371c78_3daa_4365_9ba7_631feb4e5956);
/// Written by the central, without response.
pub const TO_PERIPHERAL: Uuid = Uuid::from_u128(0x42718e07_850f_4f4c_bf5b_728aa7ba362a);
/// Notified by the peripheral.
pub const TO_CENTRAL: Uuid = Uuid::from_u128(0x444354a0_9ba8_4a4e_ad88_5f09935fc451);

/// Most connections a central keeps. Many controllers allow no more than about this many.
const MAX_CONNECTIONS: usize = 7;
/// How often to look for devices to connect to, besides reacting to advertisements.
const LOOK_EVERY: Duration = Duration::from_secs(5);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Longest one device may take over a packet, so that it does not hold up the others.
const WRITE_TIMEOUT: Duration = Duration::from_secs(1);
/// Packets that may wait to be read.
const WAITING: usize = 256;

/// Largest packet for an ATT MTU: three bytes less, and no more than an attribute may hold.
fn packet_bytes_for(mtu: u16) -> usize {
    usize::from(mtu.saturating_sub(3)).clamp(MIN_PACKET_BYTES, 512)
}

fn failed(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone)]
struct Connection {
    device: Device,
    write: Characteristic,
    /// Forwards notifications. Ends with the connection.
    reader: AbortHandle,
}

type Connections = Arc<Mutex<HashMap<PeripheralId, Connection>>>;

/// Connects to every peripheral in reach that offers [`SERVICE`], and again after a loss.
pub struct Central {
    profile: LinkProfile,
    connections: Connections,
    incoming: tokio::sync::Mutex<mpsc::Receiver<Packet>>,
    task: AbortHandle,
}

impl Central {
    /// Start scanning with the first Bluetooth adapter. If there is none, or it fails, the link
    /// is down and is tried again every few seconds.
    pub fn start(profile: LinkProfile) -> Self {
        let connections = Connections::default();
        let (found, incoming) = mpsc::channel(WAITING);
        let shared = connections.clone();
        let task = tokio::spawn(async move {
            loop {
                if let Err(error) = scan(&shared, &found).await {
                    tracing::debug!(%error, "Bluetooth scan ended");
                }
                for (_, c) in lock(&shared).drain() {
                    c.reader.abort();
                }
                sleep(LOOK_EVERY).await;
            }
        });
        Self {
            profile,
            connections,
            incoming: tokio::sync::Mutex::new(incoming),
            task: task.abort_handle(),
        }
    }
}

impl Drop for Central {
    fn drop(&mut self) {
        self.task.abort();
        for (_, c) in lock(&self.connections).drain() {
            c.reader.abort();
        }
    }
}

async fn scan(connections: &Connections, found: &mpsc::Sender<Packet>) -> io::Result<()> {
    let manager = Manager::new().await.map_err(failed)?;
    let adapters = manager.adapters().await.map_err(failed)?;
    let adapter = adapters.into_iter().next().ok_or(io::ErrorKind::NotFound)?;
    let mut events = adapter.events().await.map_err(failed)?;
    let filter = ScanFilter {
        services: vec![SERVICE],
    };
    adapter.start_scan(filter).await.map_err(failed)?;
    let mut look = tokio::time::interval(LOOK_EVERY);
    look.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            event = events.next() => match event {
                None => return Err(io::ErrorKind::UnexpectedEof.into()),
                Some(CentralEvent::DeviceDisconnected(id)) => forget(connections, &id),
                Some(_) => {}
            },
            _ = look.tick() => connect_all(&adapter, connections, found).await?,
        }
    }
}

fn forget(connections: &Connections, id: &PeripheralId) {
    if let Some(c) = lock(connections).remove(id) {
        c.reader.abort();
    }
}

async fn connect_all(
    adapter: &Adapter,
    connections: &Connections,
    found: &mpsc::Sender<Packet>,
) -> io::Result<()> {
    for device in adapter.peripherals().await.map_err(failed)? {
        let id = device.id();
        let known = lock(connections).contains_key(&id);
        if known {
            // Not every platform reports each disconnection.
            if !device.is_connected().await.unwrap_or(false) {
                forget(connections, &id);
            }
            continue;
        }
        // The scan filter is only a hint on some platforms.
        let offers =
            matches!(device.properties().await, Ok(Some(p)) if p.services.contains(&SERVICE));
        if !offers || lock(connections).len() >= MAX_CONNECTIONS {
            continue;
        }
        match timeout(CONNECT_TIMEOUT, connect(&device, found)).await {
            Ok(Ok(connection)) => {
                lock(connections).insert(id, connection);
            }
            failure => {
                if let Ok(Err(error)) = failure {
                    tracing::debug!(%error, "Bluetooth connection failed");
                }
                let _ = device.disconnect().await;
            }
        }
    }
    Ok(())
}

async fn connect(device: &Device, found: &mpsc::Sender<Packet>) -> io::Result<Connection> {
    device.connect().await.map_err(failed)?;
    device.discover_services().await.map_err(failed)?;
    let characteristics = device.characteristics();
    let find = |uuid| {
        characteristics
            .iter()
            .find(|c| c.uuid == uuid && c.service_uuid == SERVICE)
            .cloned()
            .ok_or(io::ErrorKind::NotFound)
    };
    let write = find(TO_PERIPHERAL)?;
    let notify = find(TO_CENTRAL)?;
    let mut notifications = device.notifications().await.map_err(failed)?;
    device.subscribe(&notify).await.map_err(failed)?;
    let found = found.clone();
    let address = device.id().to_string().into_bytes();
    let reader = tokio::spawn(async move {
        while let Some(n) = notifications.next().await {
            if n.uuid == TO_CENTRAL {
                // A full queue loses the packet, as a radio would.
                let _ = found.try_send(Packet {
                    address: address.clone(),
                    data: n.value,
                });
            }
        }
    });
    Ok(Connection {
        device: device.clone(),
        write,
        reader: reader.abort_handle(),
    })
}

async fn next(incoming: &tokio::sync::Mutex<mpsc::Receiver<Packet>>) -> io::Result<Packet> {
    let packet = incoming.lock().await.recv().await;
    packet.ok_or_else(|| io::ErrorKind::UnexpectedEof.into())
}

impl Link for Central {
    fn profile(&self) -> LinkProfile {
        self.profile.clone()
    }

    fn packet_bytes(&self) -> usize {
        lock(&self.connections)
            .values()
            .map(|c| packet_bytes_for(c.device.mtu()))
            .min()
            .unwrap_or(MIN_PACKET_BYTES)
    }

    fn send<'a>(&'a self, packet: &'a [u8]) -> BoxFuture<'a, io::Result<()>> {
        Box::pin(async move {
            let all: Vec<_> = lock(&self.connections).values().cloned().collect();
            if all.is_empty() {
                return Err(io::ErrorKind::NotConnected.into());
            }
            let mut result = Ok(());
            for c in all {
                let write = c.device.write(&c.write, packet, WriteType::WithoutResponse);
                match timeout(WRITE_TIMEOUT, write).await {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => result = Err(failed(e)),
                    Err(_) => result = Err(io::ErrorKind::TimedOut.into()),
                }
            }
            result
        })
    }

    fn recv(&self) -> BoxFuture<'_, io::Result<Packet>> {
        Box::pin(next(&self.incoming))
    }
}

#[cfg(target_os = "linux")]
pub use peripheral::Peripheral;

#[cfg(target_os = "linux")]
mod peripheral {
    use super::*;
    use bluer::adv::Advertisement;
    use bluer::gatt::local::{
        Application, Characteristic, CharacteristicNotify, CharacteristicNotifyMethod,
        CharacteristicWrite, CharacteristicWriteMethod, Service,
    };
    use futures_util::FutureExt;
    use std::sync::atomic::{AtomicU16, AtomicUsize, Ordering};
    use tokio::sync::broadcast;

    /// Packets that may wait for a slow central.
    const OUTGOING: usize = 64;
    /// The MTU before a larger one is negotiated.
    const DEFAULT_MTU: u16 = 23;

    /// Advertises [`SERVICE`] and lets centrals connect.
    pub struct Peripheral {
        profile: LinkProfile,
        outgoing: broadcast::Sender<Vec<u8>>,
        incoming: tokio::sync::Mutex<mpsc::Receiver<Packet>>,
        mtu: Arc<AtomicU16>,
        task: AbortHandle,
    }

    impl Peripheral {
        /// Start advertising with the default Bluetooth adapter. If that fails, the link is down
        /// and is tried again every few seconds.
        ///
        /// Until a central has written something, its MTU is not known and packets have 20 bytes.
        pub fn start(profile: LinkProfile) -> Self {
            let (outgoing, _) = broadcast::channel(OUTGOING);
            let (found, incoming) = mpsc::channel(WAITING);
            let mtu = Arc::new(AtomicU16::new(DEFAULT_MTU));
            let shared = (outgoing.clone(), mtu.clone());
            let task = tokio::spawn(async move {
                let (outgoing, mtu) = shared;
                let listeners = Arc::new(AtomicUsize::new(0));
                loop {
                    if let Err(error) = serve(&outgoing, &found, &mtu, &listeners).await {
                        tracing::debug!(%error, "Bluetooth service ended");
                    }
                    sleep(LOOK_EVERY).await;
                }
            });
            Self {
                profile,
                outgoing,
                incoming: tokio::sync::Mutex::new(incoming),
                mtu,
                task: task.abort_handle(),
            }
        }
    }

    impl Drop for Peripheral {
        fn drop(&mut self) {
            self.task.abort();
        }
    }

    /// Counts a subscribed central for as long as it is subscribed. When the last one leaves,
    /// the MTU goes back to its default, since the next one may have a smaller one.
    struct Listener {
        listeners: Arc<AtomicUsize>,
        mtu: Arc<AtomicU16>,
    }

    impl Listener {
        fn new(listeners: Arc<AtomicUsize>, mtu: Arc<AtomicU16>) -> Self {
            if listeners.fetch_add(1, Ordering::Relaxed) > 0 {
                // A second central: nothing is known about its MTU yet.
                mtu.store(DEFAULT_MTU, Ordering::Relaxed);
            }
            Self { listeners, mtu }
        }
    }

    impl Drop for Listener {
        fn drop(&mut self) {
            if self.listeners.fetch_sub(1, Ordering::Relaxed) == 1 {
                self.mtu.store(DEFAULT_MTU, Ordering::Relaxed);
            }
        }
    }

    async fn serve(
        outgoing: &broadcast::Sender<Vec<u8>>,
        found: &mpsc::Sender<Packet>,
        mtu: &Arc<AtomicU16>,
        listeners: &Arc<AtomicUsize>,
    ) -> io::Result<()> {
        let session = bluer::Session::new().await.map_err(failed)?;
        let adapter = session.default_adapter().await.map_err(failed)?;
        adapter.set_powered(true).await.map_err(failed)?;

        let write = {
            let (found, mtu, listeners) = (found.clone(), mtu.clone(), listeners.clone());
            // The smallest MTU among the centrals counts, and it is learned from their writes.
            // With one central, its latest value is right.
            let smallest = Arc::new(Mutex::new(HashMap::new()));
            CharacteristicWriteMethod::Fun(Box::new(move |data, request| {
                {
                    let mut known = lock(&smallest);
                    if listeners.load(Ordering::Relaxed) <= 1 {
                        known.clear();
                    }
                    known.insert(request.device_address, request.mtu);
                    if known.len() >= listeners.load(Ordering::Relaxed) {
                        let least = known.values().copied().min().unwrap_or(DEFAULT_MTU);
                        mtu.store(least, Ordering::Relaxed);
                    }
                }
                let _ = found.try_send(Packet {
                    address: request.device_address.to_string().into_bytes(),
                    data,
                });
                async { Ok(()) }.boxed()
            }))
        };
        let notify = {
            let (outgoing, mtu, listeners) = (outgoing.clone(), mtu.clone(), listeners.clone());
            CharacteristicNotifyMethod::Fun(Box::new(move |mut notifier| {
                let mut packets = outgoing.subscribe();
                let listener = Listener::new(listeners.clone(), mtu.clone());
                async move {
                    tokio::spawn(async move {
                        let _listener = listener;
                        let stopped = notifier.stopped();
                        tokio::pin!(stopped);
                        loop {
                            let packet = tokio::select! {
                                () = &mut stopped => return,
                                packet = packets.recv() => packet,
                            };
                            match packet {
                                Ok(packet) => {
                                    if notifier.notify(packet).await.is_err() {
                                        return;
                                    }
                                }
                                // Too slow for this central: it misses some packets.
                                Err(broadcast::error::RecvError::Lagged(_)) => {}
                                Err(broadcast::error::RecvError::Closed) => return,
                            }
                        }
                    });
                }
                .boxed()
            }))
        };
        let service = Service {
            uuid: SERVICE,
            primary: true,
            characteristics: vec![
                Characteristic {
                    uuid: TO_PERIPHERAL,
                    write: Some(CharacteristicWrite {
                        write_without_response: true,
                        method: write,
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                Characteristic {
                    uuid: TO_CENTRAL,
                    notify: Some(CharacteristicNotify {
                        notify: true,
                        method: notify,
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let application = Application {
            services: vec![service],
            ..Default::default()
        };
        // Both end when these are dropped.
        let _application = adapter
            .serve_gatt_application(application)
            .await
            .map_err(failed)?;
        let advertisement = Advertisement {
            service_uuids: [SERVICE].into_iter().collect(),
            discoverable: Some(true),
            ..Default::default()
        };
        let _advertisement = adapter.advertise(advertisement).await.map_err(failed)?;
        loop {
            sleep(LOOK_EVERY).await;
            if !adapter.is_powered().await.map_err(failed)? {
                return Err(io::ErrorKind::NotConnected.into());
            }
        }
    }

    impl Link for Peripheral {
        fn profile(&self) -> LinkProfile {
            self.profile.clone()
        }

        fn packet_bytes(&self) -> usize {
            packet_bytes_for(self.mtu.load(Ordering::Relaxed))
        }

        fn send<'a>(&'a self, packet: &'a [u8]) -> BoxFuture<'a, io::Result<()>> {
            Box::pin(async move {
                self.outgoing
                    .send(packet.to_vec())
                    .map(|_| ())
                    .map_err(|_| io::ErrorKind::NotConnected.into())
            })
        }

        fn recv(&self) -> BoxFuture<'_, io::Result<Packet>> {
            Box::pin(next(&self.incoming))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_fit_the_negotiated_mtu() {
        for (mtu, bytes) in [(0, 20), (23, 20), (185, 182), (247, 244), (517, 512)] {
            assert_eq!(packet_bytes_for(mtu), bytes);
        }
    }

    /// Without an adapter, as in CI, the links are down but do no harm.
    #[tokio::test]
    async fn no_adapter_means_no_connection() {
        let profile = LinkProfile::fast("ble");
        let central = Central::start(profile.clone());
        assert_eq!(central.packet_bytes(), MIN_PACKET_BYTES);
        assert!(central.send(b"x").await.is_err());
        #[cfg(target_os = "linux")]
        {
            let peripheral = Peripheral::start(profile);
            assert_eq!(peripheral.packet_bytes(), MIN_PACKET_BYTES);
            assert!(peripheral.send(b"x").await.is_err());
        }
    }
}
