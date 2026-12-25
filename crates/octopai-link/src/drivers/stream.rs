//! Any byte stream: serial ports, and through them LoRa and 900 MHz modems.

use crate::link::{BoxFuture, Link, LinkProfile, Packet};
use crate::packet::{to_stream, StreamReader, MAX_STREAM_PACKET_BYTES, MIN_PACKET_BYTES};
use std::collections::VecDeque;
use std::future::Future;
use std::io;
use std::sync::Arc;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{Mutex, Notify};

type Reader = Box<dyn AsyncRead + Send + Unpin>;
type Writer = Box<dyn AsyncWrite + Send + Unpin>;
type Open = Box<dyn Fn() -> BoxFuture<'static, io::Result<(Reader, Writer)>> + Send + Sync>;

struct Incoming {
    reader: Option<Reader>,
    decoder: StreamReader,
    ready: VecDeque<Vec<u8>>,
}

/// Carries packets over a byte stream, with a checksum on each.
///
/// Works with modems that pass bytes through unchanged. A modem that needs commands to send has
/// to be put into its transparent mode first.
pub struct StreamLink {
    profile: LinkProfile,
    packet_bytes: usize,
    incoming: Mutex<Incoming>,
    writer: Mutex<Option<Writer>>,
    open: Option<Open>,
    /// The writer noticed that the stream is gone.
    broken: Arc<Notify>,
}

impl StreamLink {
    /// Use an open stream. When it ends, the link stays down.
    ///
    /// `packet_bytes` is the largest packet, before framing. For a radio, choose it so that a
    /// packet and up to 10 bytes of framing fit into what the modem sends at once.
    pub fn new(
        profile: LinkProfile,
        packet_bytes: usize,
        stream: impl AsyncRead + AsyncWrite + Send + 'static,
    ) -> Self {
        let mut link = Self::closed(profile, packet_bytes, None);
        let (reader, writer) = halves(stream);
        link.incoming.get_mut().reader = Some(reader);
        *link.writer.get_mut() = Some(writer);
        link
    }

    /// Open the stream with `open`, and again whenever it fails.
    pub fn reopening<S, F>(
        profile: LinkProfile,
        packet_bytes: usize,
        open: impl Fn() -> F + Send + Sync + 'static,
    ) -> Self
    where
        S: AsyncRead + AsyncWrite + Send + 'static,
        F: Future<Output = io::Result<S>> + Send + 'static,
    {
        let open: Open = Box::new(move || {
            let opening = open();
            Box::pin(async move { opening.await.map(halves) })
        });
        Self::closed(profile, packet_bytes, Some(open))
    }

    /// Open a serial port such as `/dev/ttyUSB0` or `COM3` with 8 data bits, no parity and one
    /// stop bit, and again if it is unplugged.
    #[cfg(feature = "serial-port")]
    pub fn serial_port(
        profile: LinkProfile,
        packet_bytes: usize,
        path: impl Into<std::path::PathBuf>,
        baud: u32,
    ) -> Self {
        let path = path.into();
        Self::reopening(profile, packet_bytes, move || {
            let port = serial2_tokio::SerialPort::open(&path, baud);
            async move { port }
        })
    }

    fn closed(profile: LinkProfile, packet_bytes: usize, open: Option<Open>) -> Self {
        Self {
            profile,
            packet_bytes: packet_bytes.clamp(MIN_PACKET_BYTES, MAX_STREAM_PACKET_BYTES),
            incoming: Mutex::new(Incoming {
                reader: None,
                decoder: StreamReader::new(),
                ready: VecDeque::new(),
            }),
            writer: Mutex::new(None),
            open,
            broken: Arc::new(Notify::new()),
        }
    }

    async fn reopen(&self, incoming: &mut Incoming) -> io::Result<()> {
        let Some(open) = &self.open else {
            return Err(io::ErrorKind::UnexpectedEof.into());
        };
        // Close the old stream first: a serial port can be open only once.
        *self.writer.lock().await = None;
        let (reader, writer) = open().await?;
        *self.writer.lock().await = Some(writer);
        incoming.reader = Some(reader);
        incoming.decoder = StreamReader::new();
        Ok(())
    }
}

fn halves(stream: impl AsyncRead + AsyncWrite + Send + 'static) -> (Reader, Writer) {
    let (reader, writer) = tokio::io::split(stream);
    (Box::new(reader), Box::new(writer))
}

impl Link for StreamLink {
    fn profile(&self) -> LinkProfile {
        self.profile.clone()
    }

    fn packet_bytes(&self) -> usize {
        self.packet_bytes
    }

    fn send<'a>(&'a self, packet: &'a [u8]) -> BoxFuture<'a, io::Result<()>> {
        /// Clears the writer slot and wakes `recv` if a write fails OR if the `send` future is
        /// dropped (cancelled, e.g. by a caller timeout) before the full framed packet is flushed.
        struct ResetOnDrop<'g> {
            slot: &'g mut Option<Writer>,
            broken: &'g Notify,
            armed: bool,
        }

        impl Drop for ResetOnDrop<'_> {
            fn drop(&mut self) {
                if self.armed {
                    *self.slot = None;
                    self.broken.notify_one();
                }
            }
        }

        Box::pin(async move {
            let mut slot = self.writer.lock().await;
            if slot.is_none() {
                return Err(io::ErrorKind::NotConnected.into());
            }
            let mut guard = ResetOnDrop {
                slot: &mut slot,
                broken: &self.broken,
                armed: true,
            };
            let writer = guard.slot.as_mut().expect("checked is_some above");
            writer.write_all(&to_stream(packet)).await?;
            writer.flush().await?;
            guard.armed = false;
            Ok(())
        })
    }

    fn recv(&self) -> BoxFuture<'_, io::Result<Packet>> {
        Box::pin(async move {
            let mut incoming = self.incoming.lock().await;
            let incoming = &mut *incoming;
            loop {
                if let Some(data) = incoming.ready.pop_front() {
                    return Ok(Packet {
                        address: Vec::new(),
                        data,
                    });
                }
                let Some(reader) = incoming.reader.as_mut() else {
                    self.reopen(incoming).await?;
                    continue;
                };
                let mut buffer = [0u8; 1024];
                let read = tokio::select! {
                    read = reader.read(&mut buffer) => read,
                    () = self.broken.notified() => Err(io::ErrorKind::BrokenPipe.into()),
                };
                match read {
                    Ok(0) => {
                        incoming.reader = None;
                        return Err(io::ErrorKind::UnexpectedEof.into());
                    }
                    Ok(n) => {
                        let ready = &mut incoming.ready;
                        incoming
                            .decoder
                            .feed(&buffer[..n], |packet| ready.push_back(packet));
                    }
                    Err(e) => {
                        incoming.reader = None;
                        return Err(e);
                    }
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::pin::Pin;
    use std::task::{Context, Poll};
    use std::time::Duration;

    /// A stream whose writes always stall after accepting 0 bytes, simulating a hung serial port.
    struct StalledStream;

    impl AsyncRead for StalledStream {
        fn poll_read(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            _buf: &mut tokio::io::ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            Poll::Pending
        }
    }

    impl AsyncWrite for StalledStream {
        fn poll_write(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            _buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            Poll::Pending
        }

        fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Pending
        }

        fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Pending
        }
    }

    #[tokio::test]
    async fn cancelled_send_clears_writer_slot_and_signals_broken() {
        let link = StreamLink::new(LinkProfile::fast("stalled"), 200, StalledStream);
        let timed_out = tokio::time::timeout(Duration::from_millis(20), link.send(b"hello")).await;
        assert!(timed_out.is_err(), "stalled write must time out");

        // After cancellation mid-write, the writer slot must be cleared so subsequent sends fail
        // fast with NotConnected (and reopening links reconnect cleanly) instead of writing into a
        // half-framed stream.
        let err = link.send(b"next").await.unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotConnected);

        // `recv` must also observe the `broken` notification instead of hanging forever.
        let recv_err = tokio::time::timeout(Duration::from_millis(50), link.recv())
            .await
            .expect("recv must wake on broken notification")
            .unwrap_err();
        assert_eq!(recv_err.kind(), io::ErrorKind::BrokenPipe);
    }
}
