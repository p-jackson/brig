use std::io::{self, ErrorKind, IoSlice};
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll, ready};
use std::time::Duration;

use brig_domain::RefusalRowKind;
use brig_proto::{Frame, FrameReader, NotHttp2};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};
use tonic::transport::Server;
use tonic::transport::server::Connected;

use crate::Clock;
use crate::feed::{Feed, Unstored};
use crate::refusals::{Detail, Recorder};

const BETWEEN_PINGS: Duration = Duration::from_secs(30);
const TIME_TO_ANSWER_A_PING: Duration = Duration::from_secs(20);
const WINDOW_BYTES: u32 = 65_535;
const MOST_STREAMS: u32 = 8;
const MOST_RESETS_AFTER_ERRORS: usize = 32;
const TIME_TO_FINISH_THE_HANDSHAKE: Duration = Duration::from_secs(10);
const MOST_CONNECTIONS_TO_A_WORKER_PORT: usize = 16;
const NO_ERROR: u32 = 0;
const ENHANCE_YOUR_CALM: u32 = 11;
const NO_STREAM_IN_PARTICULAR: u32 = u32::MAX >> 1;

type Moment = Pin<Box<dyn Future<Output = ()> + Send>>;

pub fn http2_server() -> Server {
    Server::builder()
        .accept_http1(false)
        .http2_keepalive_interval(Some(BETWEEN_PINGS))
        .http2_keepalive_timeout(Some(TIME_TO_ANSWER_A_PING))
        .initial_stream_window_size(WINDOW_BYTES)
        .initial_connection_window_size(WINDOW_BYTES)
        .max_concurrent_streams(MOST_STREAMS)
        .http2_max_local_error_reset_streams(Some(MOST_RESETS_AFTER_ERRORS))
}

pub struct Admission {
    worker_port: Option<(Arc<Semaphore>, Recorder)>,
    clock: Clock,
    cut: watch::Receiver<()>,
}

impl Admission {
    pub fn new(recorder: Option<Recorder>, clock: Clock, cut: watch::Receiver<()>) -> Self {
        Self {
            worker_port: recorder.map(|recorder| {
                let places = Semaphore::new(MOST_CONNECTIONS_TO_A_WORKER_PORT);
                (Arc::new(places), recorder)
            }),
            clock,
            cut,
        }
    }

    pub fn admit<C>(&self, io: C) -> Option<Connection<C>> {
        let (place, recorder) = match &self.worker_port {
            Some((places, recorder)) => {
                let Ok(place) = Arc::clone(places).try_acquire_owned() else {
                    recorder.record(RefusalRowKind::ConnectionOverCap, Detail::default());
                    return None;
                };
                (Some(place), Some(recorder.clone()))
            }
            None => (None, None),
        };
        let (clock, admitted_at) = (self.clock.clone(), self.clock.now());
        let mut cut = self.cut.clone();
        Some(Connection {
            io,
            caller: Caller::default(),
            handshake_time_is_up: Some(Box::pin(async move {
                clock
                    .sleep_since(admitted_at, TIME_TO_FINISH_THE_HANDSHAKE)
                    .await;
            })),
            incoming: Some(FrameReader::of_client()),
            outgoing: FrameReader::of_server(),
            unanswered_ping: None,
            is_caller_leaving: false,
            recorder,
            cut: Box::pin(async move {
                let _ = cut.changed().await;
            }),
            ended: None,
            _place: place,
        })
    }
}

#[derive(Clone, Default)]
pub struct Caller(pub Arc<Presence>);

#[derive(Default)]
pub struct Presence(OnceLock<Feed>);

impl Presence {
    pub fn tell_when_it_ends(&self, feed: &Feed) {
        self.0.get_or_init(|| feed.clone());
    }
}

impl Drop for Presence {
    fn drop(&mut self) {
        if let Some(feed) = self.0.get() {
            feed.tell_unstored(Unstored::Panes);
        }
    }
}

pub struct Connection<C> {
    io: C,
    caller: Caller,
    handshake_time_is_up: Option<Moment>,
    incoming: Option<FrameReader>,
    outgoing: FrameReader,
    unanswered_ping: Option<[u8; 8]>,
    is_caller_leaving: bool,
    recorder: Option<Recorder>,
    cut: Moment,
    ended: Option<ErrorKind>,
    _place: Option<OwnedSemaphorePermit>,
}

impl<C> Connection<C> {
    fn check_open(&mut self, context: &mut Context<'_>) -> io::Result<()> {
        if self.ended.is_none() {
            if self.cut.as_mut().poll(context).is_ready() {
                self.ended = Some(ErrorKind::ConnectionAborted);
            } else if let Some(time_is_up) = &mut self.handshake_time_is_up
                && time_is_up.as_mut().poll(context).is_ready()
            {
                self.ended = Some(ErrorKind::TimedOut);
                self.record_once(RefusalRowKind::HandshakeTimeout);
            }
        }
        self.ended.map_or(Ok(()), |kind| Err(kind.into()))
    }

    fn follow_received(&mut self, mut bytes: &[u8]) {
        while let Some(incoming) = &mut self.incoming {
            match incoming.next(&mut bytes) {
                Ok(Some(frame)) => {
                    self.handshake_time_is_up = None;
                    match frame {
                        Frame::Pong(value) if self.unanswered_ping == Some(value) => {
                            self.unanswered_ping = None;
                        }
                        Frame::GoAway { .. } => self.is_caller_leaving = true,
                        _ => {}
                    }
                }
                Ok(None) => return,
                Err(NotHttp2) => {
                    self.incoming = None;
                    self.record_once(RefusalRowKind::Http1Request);
                }
            }
        }
    }

    fn follow_sent(&mut self, mut bytes: &[u8]) {
        while let Ok(Some(frame)) = self.outgoing.next(&mut bytes) {
            match frame {
                Frame::Ping(value) => self.unanswered_ping = Some(value),
                Frame::GoAway {
                    error: ENHANCE_YOUR_CALM,
                    ..
                } => self.record_once(RefusalRowKind::ResetFlood),
                Frame::GoAway {
                    error: NO_ERROR,
                    last_stream,
                } if last_stream != NO_STREAM_IN_PARTICULAR
                    && self.unanswered_ping.is_some()
                    && !self.is_caller_leaving =>
                {
                    self.record_once(RefusalRowKind::KeepaliveTimeout);
                }
                _ => {}
            }
        }
    }

    fn record_once(&mut self, event: RefusalRowKind) {
        if let Some(recorder) = self.recorder.take() {
            recorder.record(event, Detail::default());
        }
    }
}

impl<C> Connected for Connection<C> {
    type ConnectInfo = Caller;

    fn connect_info(&self) -> Self::ConnectInfo {
        self.caller.clone()
    }
}

impl<C: AsyncRead + Unpin> AsyncRead for Connection<C> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        self.check_open(context)?;
        let already_filled = buffer.filled().len();
        ready!(Pin::new(&mut self.io).poll_read(context, buffer))?;
        self.follow_received(buffer.filled().get(already_filled..).unwrap_or_default());
        Poll::Ready(Ok(()))
    }
}

impl<C: AsyncWrite + Unpin> AsyncWrite for Connection<C> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.check_open(context)?;
        let written = ready!(Pin::new(&mut self.io).poll_write(context, bytes))?;
        self.follow_sent(bytes.get(..written).unwrap_or_default());
        Poll::Ready(Ok(written))
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        slices: &[IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        self.check_open(context)?;
        let written = ready!(Pin::new(&mut self.io).poll_write_vectored(context, slices))?;
        let mut left = written;
        for slice in slices {
            let sent = slice.get(..left.min(slice.len())).unwrap_or_default();
            self.follow_sent(sent);
            left -= sent.len();
        }
        Poll::Ready(Ok(written))
    }

    fn is_write_vectored(&self) -> bool {
        self.io.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(context)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(context)
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "these tests time hyper's pings with tokio's paused time"
)]
mod tests {
    use jiff::Timestamp;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpStream, UnixStream};
    use tokio::time::{Instant, pause, resume, timeout};

    use super::*;
    use crate::Door;
    use crate::refusals::tests::counts;
    use crate::server::tests::{Served, new_worker};

    const PATIENCE: Duration = Duration::from_secs(20);
    const PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
    const EMPTY_SETTINGS: &[u8] = b"\0\0\0\x04\0\0\0\0\0";
    const SETTINGS: u8 = 4;
    const GO_AWAY: u8 = 7;

    trait Raw: AsyncRead + AsyncWrite + Unpin {}

    impl<C: AsyncRead + AsyncWrite + Unpin> Raw for C {}

    struct Doors {
        served: Served,
        port: u16,
    }

    impl Doors {
        async fn open(clock: Clock) -> Self {
            let served = Served::new(clock).await;
            let registered = served
                .coordinator
                .register_worker(new_worker("ada"), Door::Socket)
                .await;
            let port = registered.unwrap().port;
            Self { served, port }
        }

        async fn worker_port(&self) -> TcpStream {
            TcpStream::connect(("127.0.0.1", self.port)).await.unwrap()
        }

        async fn both(&self) -> [Box<dyn Raw>; 2] {
            let socket = UnixStream::connect(self.served.socket()).await.unwrap();
            [Box::new(self.worker_port().await), Box::new(socket)]
        }

        async fn events(&self) -> Vec<(RefusalRowKind, u64)> {
            counts(&self.served.coordinator).await
        }
    }

    async fn read_frame(connection: &mut (impl Raw + ?Sized)) -> io::Result<(u8, Vec<u8>)> {
        let mut header = [0; 9];
        connection.read_exact(&mut header).await?;
        let length = u32::from_be_bytes([0, header[0], header[1], header[2]]);
        let mut payload = vec![0; length as usize];
        connection.read_exact(&mut payload).await?;
        Ok((header[3], payload))
    }

    async fn read_until_closed(connection: &mut (impl Raw + ?Sized)) -> Vec<u8> {
        let mut received = Vec::new();
        let _ = timeout(PATIENCE * 5, connection.read_to_end(&mut received))
            .await
            .unwrap();
        received
    }

    async fn is_admitted(connection: &mut (impl Raw + ?Sized)) -> bool {
        let answer = timeout(PATIENCE, read_frame(connection)).await.unwrap();
        answer.is_ok_and(|(kind, _)| kind == SETTINGS)
    }

    #[tokio::test]
    async fn a_worker_port_takes_sixteen_connections_and_the_socket_any_number() {
        let doors = Doors::open(Clock::system()).await;
        let mut held = Vec::new();
        for _ in 0..16 {
            let mut connection = doors.worker_port().await;
            assert!(is_admitted(&mut connection).await);
            held.push(connection);
        }
        assert_eq!(doors.events().await, []);
        for _ in 0..2 {
            assert!(!is_admitted(&mut doors.worker_port().await).await);
        }
        let over_the_cap = [(RefusalRowKind::ConnectionOverCap, 2)];
        assert_eq!(doors.events().await, over_the_cap);
        let mut on_the_socket = Vec::new();
        for _ in 0..20 {
            let mut connection = UnixStream::connect(doors.served.socket()).await.unwrap();
            assert!(is_admitted(&mut connection).await);
            on_the_socket.push(connection);
        }

        held.pop();
        let place_is_free = async { while !is_admitted(&mut doors.worker_port().await).await {} };
        timeout(PATIENCE, place_is_free).await.unwrap();
    }

    #[tokio::test]
    async fn a_connection_that_does_not_finish_its_handshake_is_dropped_after_ten_seconds() {
        let (time, clock) = Clock::set_at(Timestamp::UNIX_EPOCH);
        let doors = Doors::open(clock).await;
        let only_the_preface = PREFACE.to_vec();
        let part_of_the_settings = [PREFACE, b"\0\0\x06\x04\0\0\0\0\0\0\x03"].concat();
        let mut stalled = Vec::new();
        for sent in [Vec::new(), only_the_preface, part_of_the_settings] {
            for mut connection in doors.both().await {
                connection.write_all(&sent).await.unwrap();
                assert!(is_admitted(&mut *connection).await);
                stalled.push(connection);
            }
        }
        let mut finished = doors.both().await;
        for connection in &mut finished {
            let handshake = [PREFACE, EMPTY_SETTINGS].concat();
            connection.write_all(&handshake).await.unwrap();
            assert!(is_admitted(&mut **connection).await);
            let (kind, _) = read_frame(&mut **connection).await.unwrap();
            assert_eq!(kind, SETTINGS);
        }

        time.pass(TIME_TO_FINISH_THE_HANDSHAKE);
        for mut connection in stalled {
            read_until_closed(&mut *connection).await;
        }
        let timed_out = [(RefusalRowKind::HandshakeTimeout, 3)];
        assert_eq!(doors.events().await, timed_out);
        for mut connection in finished {
            let ping = b"\0\0\x08\x06\0\0\0\0\0brigbrig";
            connection.write_all(ping).await.unwrap();
            let answer = timeout(PATIENCE, read_frame(&mut *connection)).await;
            assert_eq!(answer.unwrap().unwrap().1, b"brigbrig");
        }
    }

    #[tokio::test]
    async fn both_doors_announce_the_same_limits() {
        let doors = Doors::open(Clock::system()).await;
        for mut connection in doors.both().await {
            let (kind, settings) = read_frame(&mut *connection).await.unwrap();
            assert_eq!(kind, SETTINGS);
            let settings: Vec<(u8, u32)> = settings
                .chunks(6)
                .map(|entry| {
                    let value = [entry[2], entry[3], entry[4], entry[5]];
                    (entry[1], u32::from_be_bytes(value))
                })
                .collect();
            let (most_streams, window) = (3, 4);
            assert!(settings.contains(&(most_streams, 8)), "{settings:?}");
            assert!(settings.contains(&(window, 65_535)), "{settings:?}");
        }
    }

    #[tokio::test]
    async fn a_caller_that_stops_answering_pings_is_dropped() {
        let doors = Doors::open(Clock::system()).await;
        let mut silent = doors.both().await;
        for connection in &mut silent {
            let handshake = [PREFACE, EMPTY_SETTINGS].concat();
            connection.write_all(&handshake).await.unwrap();
            assert!(is_admitted(&mut **connection).await);
            assert!(is_admitted(&mut **connection).await);
        }
        pause();
        let silent_from = Instant::now();
        for connection in &mut silent {
            read_until_closed(&mut **connection).await;
            let waited = silent_from.elapsed().as_secs();
            assert!((49..=51).contains(&waited), "{waited}");
        }
        resume();
        let dropped = [(RefusalRowKind::KeepaliveTimeout, 1)];
        assert_eq!(doors.events().await, dropped);
    }

    #[tokio::test]
    async fn a_caller_that_sends_anything_but_the_answer_to_a_ping_is_dropped_all_the_same() {
        const PING: u8 = 6;
        let doors = Doors::open(Clock::system()).await;
        let mut connection = doors.worker_port().await;
        let handshake = [PREFACE, EMPTY_SETTINGS].concat();
        connection.write_all(&handshake).await.unwrap();
        assert!(is_admitted(&mut connection).await);
        assert!(is_admitted(&mut connection).await);
        pause();
        loop {
            let (kind, _) = read_frame(&mut connection).await.unwrap();
            if kind == PING {
                break;
            }
        }
        let answer_to_another = b"\0\0\x08\x06\x01\0\0\0\0brigbrig";
        connection.write_all(answer_to_another).await.unwrap();
        connection.write_all(EMPTY_SETTINGS).await.unwrap();
        read_until_closed(&mut connection).await;
        resume();
        let dropped = [(RefusalRowKind::KeepaliveTimeout, 1)];
        assert_eq!(doors.events().await, dropped);
    }

    #[tokio::test]
    async fn a_caller_that_leaves_is_nothing_to_record_even_with_a_ping_on_its_way() {
        const PING: u8 = 6;
        let doors = Doors::open(Clock::system()).await;
        let mut connection = doors.worker_port().await;
        let handshake = [PREFACE, EMPTY_SETTINGS].concat();
        connection.write_all(&handshake).await.unwrap();
        pause();
        for _ in 0..3 {
            let value = loop {
                let (kind, payload) = read_frame(&mut connection).await.unwrap();
                if kind == PING {
                    break payload;
                }
            };
            let answer = [b"\0\0\x08\x06\x01\0\0\0\0", &value[..]].concat();
            connection.write_all(&answer).await.unwrap();
        }
        let leaving = b"\0\0\x08\x07\0\0\0\0\0\0\0\0\0\0\0\0\0";
        connection.write_all(leaving).await.unwrap();
        read_until_closed(&mut connection).await;
        resume();
        assert_eq!(doors.events().await, []);
    }

    #[tokio::test]
    async fn a_caller_whose_requests_keep_breaking_the_protocol_is_dropped() {
        let doors = Doors::open(Clock::system()).await;
        for (requests, is_dropped) in [(32, false), (40, true)] {
            for mut connection in doors.both().await {
                let mut sent = [PREFACE, EMPTY_SETTINGS].concat();
                for request in 0..requests {
                    let stream: u32 = 2 * request + 1;
                    sent.extend(b"\0\0\0\x01\x05");
                    sent.extend(stream.to_be_bytes());
                }
                sent.extend(b"\0\0\x08\x06\0\0\0\0\0brigbrig");
                let _ = connection.write_all(&sent).await;
                let ended_by = loop {
                    let frame = timeout(PATIENCE, read_frame(&mut *connection)).await;
                    match frame.unwrap() {
                        Ok((GO_AWAY, _)) | Err(_) => break "dropped",
                        Ok((_, payload)) if payload == b"brigbrig" => break "answered",
                        Ok(_) => {}
                    }
                };
                assert_eq!(ended_by == "dropped", is_dropped, "{requests}");
            }
        }
        let flooded = [(RefusalRowKind::ResetFlood, 1)];
        assert_eq!(doors.events().await, flooded);
    }

    #[tokio::test]
    async fn http_1_is_refused() {
        let doors = Doors::open(Clock::system()).await;
        for mut connection in doors.both().await {
            let request = b"GET / HTTP/1.1\r\nhost: localhost\r\n\r\n";
            connection.write_all(request).await.unwrap();
            let answer = read_until_closed(&mut *connection).await;
            assert!(!String::from_utf8_lossy(&answer).contains("HTTP/1.1"));
        }
        let http_1 = [(RefusalRowKind::Http1Request, 1)];
        assert_eq!(doors.events().await, http_1);
    }
}
