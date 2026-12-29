//! probe-client: throwaway Worker CLI / host CLI stand-in for the tonic probe.
//!
//!   probe-client <TARGET> <TOKEN> [FLAGS] <COMMAND> [ARGS]
//!
//! TARGET is `http://127.0.0.1:PORT` (cleartext HTTP/2, prior knowledge) or
//! `unix:/absolute/socket/path`.
//!
//! FLAGS
//!   --no-token              send no authorization header
//!   --wrong-token           send a bearer token the server does not expect
//!   --timeout-ms N          per-call deadline (the grpc-timeout header)
//!   --endpoint-timeout-ms N Endpoint::timeout (client side only)
//!   --keepalive SECS        HTTP/2 keepalive pings from the client
//!   --repeat N              run the command N times, a new connection each, and tally
//!
//! COMMANDS
//!   next-task [--pad BYTES] | list-tasks | await-decision --hold SECS | add-attachment --size BYTES
//!   echo-canon              typed probe.v1.Canon round trip (nested, map, oneof)
//!   raw PATH HEX            send HEX as the message bytes of a unary call to PATH
mod raw;

use std::collections::BTreeMap;
use std::str::FromStr;
use std::time::{Duration, Instant};

use brig_proto::brig::host::v1::{self as host, host_service_client::HostServiceClient};
use brig_proto::brig::worker::v1::{self as worker, worker_service_client::WorkerServiceClient};
use brig_proto::probe::v1::{self as probe, probe_service_client::ProbeServiceClient};
use bytes::Bytes;
use sha2::{Digest, Sha256};
use tonic::transport::{Channel, Endpoint};
use tonic::{Request, Status};

struct Options {
    target: String,
    authorization: Option<String>,
    timeout: Option<Duration>,
    endpoint_timeout: Option<Duration>,
    keepalive: Option<Duration>,
    repeat: usize,
    command: Vec<String>,
}

fn usage() -> ! {
    eprintln!("usage: probe-client <TARGET> <TOKEN> [FLAGS] <COMMAND> [ARGS]  (see src/main.rs)");
    std::process::exit(2)
}

fn parse() -> Options {
    let mut args = std::env::args().skip(1);
    let (Some(target), Some(token)) = (args.next(), args.next()) else { usage() };
    let mut options = Options {
        target,
        authorization: Some(format!("Bearer {token}")),
        timeout: None,
        endpoint_timeout: None,
        keepalive: None,
        repeat: 1,
        command: Vec::new(),
    };
    let number = |args: &mut dyn Iterator<Item = String>| -> u64 {
        args.next().and_then(|v| v.parse().ok()).unwrap_or_else(|| usage())
    };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--no-token" => options.authorization = None,
            "--wrong-token" => options.authorization = Some("Bearer not-the-token".into()),
            "--timeout-ms" => options.timeout = Some(Duration::from_millis(number(&mut args))),
            "--endpoint-timeout-ms" => {
                options.endpoint_timeout = Some(Duration::from_millis(number(&mut args)))
            }
            "--keepalive" => options.keepalive = Some(Duration::from_secs(number(&mut args))),
            "--repeat" => options.repeat = number(&mut args) as usize,
            _ => {
                options.command.push(arg);
                options.command.extend(args.by_ref());
            }
        }
    }
    if options.command.is_empty() {
        usage()
    }
    options
}

impl Options {
    /// tonic's own channel: hyper-util's HTTP connector with HTTP/2 only.
    /// `unix:` targets are handled by tonic itself.
    async fn connect(&self) -> Result<Channel, tonic::transport::Error> {
        let mut endpoint = Endpoint::from_shared(self.target.clone())?;
        if let Some(timeout) = self.endpoint_timeout {
            endpoint = endpoint.timeout(timeout);
        }
        if let Some(interval) = self.keepalive {
            endpoint = endpoint.http2_keep_alive_interval(interval).keep_alive_while_idle(true);
        }
        endpoint.connect().await
    }

    fn request<T>(&self, message: T) -> Request<T> {
        let mut request = Request::new(message);
        if let Some(value) = &self.authorization {
            request.metadata_mut().insert("authorization", value.parse().expect("ascii token"));
        }
        if let Some(timeout) = self.timeout {
            request.set_timeout(timeout);
        }
        request
    }

    fn flag(&self, name: &str) -> Option<u64> {
        let at = self.command.iter().position(|a| a == name)?;
        self.command.get(at + 1)?.parse().ok()
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2).map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).expect("hex")).collect()
}

/// Deterministic filler, different on every call.
fn filler(size: usize) -> Vec<u8> {
    let mut state = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(1)
        | 1;
    let mut out = Vec::with_capacity(size + 8);
    while out.len() < size {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        out.extend_from_slice(&state.to_le_bytes());
    }
    out.truncate(size);
    out
}

/// One run of the command on a fresh connection. `Ok` carries the line to print.
async fn run(options: &Options, quiet: bool) -> Result<String, Status> {
    let channel = options
        .connect()
        .await
        .map_err(|e| Status::unavailable(format!("connect failed: {e:?}")))?;
    match options.command[0].as_str() {
        "next-task" => {
            // --pad N makes the request N bytes larger, to test a small cap.
            let pad = "x".repeat(options.flag("--pad").unwrap_or(0) as usize);
            let message = worker::NextTaskRequest { worker_id: format!("worker-7{pad}") };
            let reply = WorkerServiceClient::new(channel).next_task(options.request(message)).await?;
            let reply = reply.into_inner();
            Ok(format!("task_id={:?} title_len={} title={:.60?}", reply.task_id, reply.title.len(), reply.title))
        }
        "list-tasks" => {
            let message = host::ListTasksRequest::default();
            let reply = HostServiceClient::new(channel).list_tasks(options.request(message)).await?;
            let tasks: Vec<String> = reply
                .into_inner()
                .tasks
                .iter()
                .map(|t| format!("{}[{}]", t.task_id, t.state))
                .collect();
            Ok(format!("tasks={}", tasks.join(",")))
        }
        "await-decision" => {
            let hold = options.flag("--hold").unwrap_or(5) as u32;
            let message =
                worker::AwaitDecisionRequest { task_id: "task-0001".into(), hold_seconds: hold };
            let reply =
                WorkerServiceClient::new(channel).await_decision(options.request(message)).await?;
            let reply = reply.into_inner();
            Ok(format!("decided={} held_seconds={}", reply.decided, reply.held_seconds))
        }
        "add-attachment" => {
            let content = filler(options.flag("--size").unwrap_or(1024 * 1024) as usize);
            let sent = hex(&Sha256::digest(&content));
            if !quiet {
                println!("add-attachment: sending {} bytes sha256={sent}", content.len());
            }
            let message = worker::AddAttachmentRequest { label: "trial".into(), content };
            let reply =
                WorkerServiceClient::new(channel).add_attachment(options.request(message)).await?;
            let reply = reply.into_inner();
            let verdict = if reply.sha256_hex == sent { "MATCH" } else { "MISMATCH" };
            Ok(format!("server byte_count={} sha256={} {verdict}", reply.byte_count, reply.sha256_hex))
        }
        "echo-canon" => {
            let message = probe::Canon {
                s: "a".into(),
                n: 7,
                nums: vec![1, 2, 300],
                inner: Some(probe::Inner { name: "x".into(), n: 0 }),
                labels: [("k".to_string(), "v".to_string())].into(),
                sorted_labels: BTreeMap::from_iter((0..8).map(|i| (format!("k{i}"), "v".into()))),
                maybe: Some(0),
                between: 3,
                inners: vec![probe::Inner { name: "y".into(), n: 9 }],
                choice: Some(probe::canon::Choice::Late("l".into())),
            };
            let reply = ProbeServiceClient::new(channel).echo(options.request(message.clone())).await?;
            Ok(format!("echoed equal={}", reply.into_inner() == message))
        }
        "raw" => {
            let (Some(path), Some(text)) = (options.command.get(1), options.command.get(2)) else {
                usage()
            };
            let path = http::uri::PathAndQuery::from_str(path).expect("path");
            let mut grpc = tonic::client::Grpc::new(channel);
            grpc.ready().await.map_err(|e| Status::unavailable(format!("not ready: {e:?}")))?;
            let message = Bytes::from(unhex(text));
            let reply = grpc.unary(options.request(message), path, raw::RawCodec).await?;
            Ok(format!("response bytes (hex) {}", hex(&reply.into_inner())))
        }
        _ => usage(),
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let options = parse();
    let name = options.command.join(" ");
    let mut tally: BTreeMap<String, usize> = BTreeMap::new();
    let mut failed = false;
    for _ in 0..options.repeat {
        let started = Instant::now();
        let outcome = run(&options, options.repeat > 1).await;
        let elapsed = started.elapsed().as_secs_f64() * 1e3;
        failed |= outcome.is_err();
        let (key, line) = match outcome {
            Ok(line) => ("ok".to_string(), format!("{name}: OK {line} elapsed_ms={elapsed:.1}")),
            Err(status) => (
                format!("{:?} {:?}", status.code(), status.message()),
                format!(
                    "{name}: FAILED code={:?} message={:?} elapsed_ms={elapsed:.1}",
                    status.code(),
                    status.message()
                ),
            ),
        };
        if options.repeat == 1 {
            println!("{line}");
        }
        *tally.entry(key).or_default() += 1;
    }
    if options.repeat > 1 {
        println!("{name}: {} runs, a new connection each", options.repeat);
        for (key, count) in &tally {
            println!("  {count:3} x {key}");
        }
    }
    std::process::exit(failed as i32);
}
