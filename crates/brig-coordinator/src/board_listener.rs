use std::io;
use std::net::{Ipv4Addr, SocketAddr};

use tokio::net::{TcpListener, TcpStream};

use crate::server::PAUSE_AFTER_FAILED_ACCEPT;
use crate::{BoardPort, Clock};

/// The board's port, open and waiting for the board.
#[derive(Debug)]
pub struct BoardListener {
    listener: TcpListener,
    address: SocketAddr,
    clock: Clock,
}

impl BoardListener {
    pub(crate) async fn open(port: BoardPort, clock: Clock) -> io::Result<Self> {
        let listener = TcpListener::bind(configured_address(port)).await?;
        let address = listener.local_addr()?;
        Ok(Self {
            listener,
            address,
            clock,
        })
    }

    /// Where the board is reached.
    #[must_use]
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Accepts the next connection. A failure is logged and followed by a pause, because it is
    /// most often a lack of file descriptors and not the end of the port.
    pub async fn accept(&self) -> (TcpStream, SocketAddr) {
        loop {
            match self.listener.accept().await {
                Ok(accepted) => return accepted,
                Err(error) => {
                    tracing::warn!(%error, "could not accept a connection to the board");
                    self.clock.sleep(PAUSE_AFTER_FAILED_ACCEPT).await;
                }
            }
        }
    }
}

pub fn configured_address(port: BoardPort) -> SocketAddr {
    let number = match port {
        BoardPort::Number(number) => number.get(),
        BoardPort::OperatingSystem => 0,
    };
    (Ipv4Addr::LOCALHOST, number).into()
}
