use std::collections::BTreeSet;
use std::io::{self, ErrorKind};
use std::net::Ipv4Addr;

use brig_domain::TokenHash;
use tokio::net::TcpListener;
use tokio::sync::watch;

use crate::store::StoredWorker;
use crate::{RegisterWorkerError, WorkerPorts};

pub struct WorkerPort {
    pub worker: i64,
    pub worker_name: String,
    pub repository_name: Option<String>,
    pub token_hash: TokenHash,
    pub listener: TcpListener,
}

pub struct OpenPort {
    pub port: WorkerPort,
    pub closing: watch::Receiver<()>,
}

impl WorkerPort {
    pub async fn open(worker: StoredWorker) -> io::Result<Self> {
        Ok(Self {
            listener: listen_on(worker.port).await?,
            worker: worker.id,
            worker_name: worker.name,
            repository_name: worker.repository_name,
            token_hash: worker.token_hash,
        })
    }
}

pub async fn listen_on_free_port(
    ports: &WorkerPorts,
    of_others: &BTreeSet<u16>,
) -> Result<(u16, TcpListener), RegisterWorkerError> {
    match ports {
        WorkerPorts::Range(range) => {
            for port in range.clone().filter(|port| !of_others.contains(port)) {
                match listen_on(port).await {
                    Ok(listener) => return Ok((port, listener)),
                    Err(error) if error.kind() == ErrorKind::AddrInUse => {}
                    Err(error) => return Err(RegisterWorkerError::Listen(error)),
                }
            }
            Err(RegisterWorkerError::NoFreePort(range.clone()))
        }
        WorkerPorts::OperatingSystem => loop {
            let given = listen_on(0).await.and_then(|listener| {
                let port = listener.local_addr()?.port();
                Ok((port, listener))
            });
            let (port, listener) = given.map_err(RegisterWorkerError::Listen)?;
            if !of_others.contains(&port) {
                return Ok((port, listener));
            }
        },
    }
}

async fn listen_on(port: u16) -> io::Result<TcpListener> {
    TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn three_free_ports() -> u16 {
        for first in (20_000..30_000).step_by(3) {
            let ports = [first, first + 1, first + 2];
            let mut held = Vec::new();
            for port in ports {
                held.extend(listen_on(port).await);
            }
            if held.len() == ports.len() {
                return first;
            }
        }
        panic!("no three ports in a row are free");
    }

    #[tokio::test]
    async fn the_lowest_port_that_is_neither_in_use_nor_another_workers_is_taken() {
        let first = three_free_ports().await;
        let range = WorkerPorts::Range(first..=first + 2);
        let nobodys = BTreeSet::new();
        let (port, in_use) = listen_on_free_port(&range, &nobodys).await.unwrap();
        assert_eq!(port, first);
        assert!(in_use.local_addr().unwrap().ip().is_loopback());

        let of_another = BTreeSet::from([first + 1]);
        let (port, _also_in_use) = listen_on_free_port(&range, &of_another).await.unwrap();
        assert_eq!(port, first + 2);

        let refused = listen_on_free_port(&range, &of_another).await.unwrap_err();
        let expected = format!("no port from {first} to {} is free", first + 2);
        assert_eq!(refused.to_string(), expected);
    }
}
