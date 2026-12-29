//! proto-client: throwaway Worker / host CLI stand-in for the wire-protocol trial.
use std::{error::Error, io::Read, process::ExitCode, time::Duration, time::Instant};

use brig_proto::brig::{host::v1 as host, worker::v1 as worker};
use buffa::Message;
use bytes::Bytes;
use connectrpc::ConnectError;
use connectrpc::client::{CallOptions, ClientConfig, ClientTransport};
use http_body_util::BodyExt;
use sha2::{Digest, Sha256};

mod transport;
use transport::{H1Transport, Route};

const USAGE: &str = "\
usage: proto-client <BASE_URL> <TOKEN> [TRANSPORT] <SUBCOMMAND> [OPTIONS]

transport (default --direct; proxy variables in the environment are ignored
unless --proxy-from-env is given):
  --direct               connectrpc's own HttpClient (HTTP/1.1, no proxy support)
  --direct-raw           hand-written hyper HTTP/1.1 transport, straight to the URL's host
  --proxy http://H:P     hand-written transport via a forward proxy (absolute-form, no CONNECT)
  --proxy-from-env       as --proxy, taking the proxy from http_proxy / HTTP_PROXY
  --unix PATH            hand-written transport over a unix socket (BASE_URL only names the Host)

subcommands:
  next-task
  await-decision --hold N      server holds the call N seconds (capped at 600)
  add-attachment --size N      N random bytes; compares SHA-256 sent and returned
  no-token [--size N]          next-task (or add-attachment with --size) with no Authorization header
  unknown-field                next-task whose encoded request has one extra unknown field appended
  list-tasks                   brig.host.v1.HostService/ListTasks (the default with --unix)

options:
  --timeout-ms N               call timeout, also sent as Connect-Timeout-Ms (default 30000, or hold+30s)

exit status: 0 if the server answered the call, 1 if it failed or was refused, 2 on usage errors.";

struct Args {
    base: http::Uri,
    token: String,
    command: String,
    hold: u32,
    size: Option<usize>,
    timeout: Option<Duration>,
}

enum Mode {
    Direct,
    Raw(Route),
}

fn parse() -> Result<(Args, Mode), String> {
    let mut positional = Vec::new();
    let (mut mode, mut hold, mut size, mut timeout) = (Mode::Direct, 0, None, None);
    let mut it = std::env::args().skip(1);
    let proxy_addr = |url: &str| -> Result<String, String> {
        let addr = url.strip_prefix("http://").ok_or("proxy must be http://HOST:PORT")?;
        Ok(addr.trim_end_matches('/').to_owned())
    };
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "--direct" => mode = Mode::Direct,
            "--direct-raw" => mode = Mode::Raw(Route::Direct),
            "--proxy" => mode = Mode::Raw(Route::Proxy(proxy_addr(&value("--proxy")?)?)),
            "--proxy-from-env" => {
                let url = std::env::var("http_proxy")
                    .or_else(|_| std::env::var("HTTP_PROXY"))
                    .map_err(|_| "--proxy-from-env: neither http_proxy nor HTTP_PROXY is set")?;
                mode = Mode::Raw(Route::Proxy(proxy_addr(&url)?));
            }
            "--unix" => mode = Mode::Raw(Route::Unix(value("--unix")?.into())),
            "--hold" => hold = value("--hold")?.parse().map_err(|e| format!("--hold: {e}"))?,
            "--size" => size = Some(value("--size")?.parse().map_err(|e| format!("--size: {e}"))?),
            "--timeout-ms" => {
                let ms = value("--timeout-ms")?.parse().map_err(|e| format!("--timeout-ms: {e}"))?;
                timeout = Some(Duration::from_millis(ms));
            }
            flag if flag.starts_with("--") => return Err(format!("unknown option {flag}")),
            _ => positional.push(arg),
        }
    }
    let mut positional = positional.into_iter();
    let base = positional.next().ok_or("missing BASE_URL")?;
    let base: http::Uri = base.parse().map_err(|e| format!("BASE_URL: {e}"))?;
    if base.scheme_str() != Some("http") || base.authority().is_none() {
        return Err("BASE_URL must be http://HOST[:PORT]".into());
    }
    let token = positional.next().ok_or("missing TOKEN")?;
    let command = match (positional.next(), &mode) {
        (Some(command), _) => command,
        (None, Mode::Raw(Route::Unix(_))) => "list-tasks".to_owned(),
        (None, _) => return Err("missing SUBCOMMAND".into()),
    };
    Ok((Args { base, token, command, hold, size, timeout }, mode))
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let (args, mode) = match parse() {
        Ok(parsed) => parsed,
        Err(err) => {
            eprintln!("proto-client: {err}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match mode {
        #[cfg(feature = "builtin-client")]
        Mode::Direct => {
            println!("transport=direct (connectrpc HttpClient::plaintext) url={}", args.base);
            run(connectrpc::client::HttpClient::plaintext(), &args).await
        }
        #[cfg(not(feature = "builtin-client"))]
        Mode::Direct => {
            println!("transport=direct (built without connectrpc's client: hand-written) url={}", args.base);
            run(H1Transport(Route::Direct), &args).await
        }
        Mode::Raw(route) => {
            println!("transport={route:?} (hand-written hyper http1) url={}", args.base);
            run(H1Transport(route), &args).await
        }
    }
}

async fn run<T>(transport: T, args: &Args) -> ExitCode
where
    T: ClientTransport,
    <T::ResponseBody as http_body::Body>::Error: Into<Box<dyn Error + Send + Sync>>,
{
    let with_token = args.command != "no-token";
    let mut config = ClientConfig::new(args.base.clone());
    if with_token {
        config = config.with_default_header("authorization", format!("Bearer {}", args.token));
    }
    let default_timeout = Duration::from_secs(u64::from(args.hold) + 30);
    let options = || CallOptions::default().with_timeout(args.timeout.unwrap_or(default_timeout));
    let workers = worker::WorkerServiceClient::new(transport.clone(), config.clone());
    let mut started = Instant::now();

    let outcome: Result<String, ConnectError> = match (args.command.as_str(), args.size) {
        ("next-task", _) | ("no-token", None) => {
            let request =
                worker::NextTaskRequest { worker_id: "worker-7".into(), ..Default::default() };
            workers.next_task_with_options(request, options()).await.map(|r| {
                let r = r.into_owned();
                format!("task_id={:?} title={:?}", r.task_id, r.title)
            })
        }
        ("await-decision", _) => {
            let request = worker::AwaitDecisionRequest {
                task_id: "task-0001".into(),
                hold_seconds: args.hold,
                ..Default::default()
            };
            workers.await_decision_with_options(request, options()).await.map(|r| {
                let r = r.into_owned();
                format!("decided={} held_seconds={}", r.decided, r.held_seconds)
            })
        }
        ("add-attachment", size) | ("no-token", size) => {
            let mut content = vec![0u8; size.unwrap_or(1024)];
            std::fs::File::open("/dev/urandom")
                .and_then(|mut f| f.read_exact(&mut content))
                .expect("read /dev/urandom");
            let sent = hex(&Sha256::digest(&content));
            println!("{}: sending {} bytes sha256={sent}", args.command, content.len());
            let request = worker::AddAttachmentRequest {
                label: "trial.bin".into(),
                content,
                ..Default::default()
            };
            started = Instant::now(); // time the call, not the random bytes
            workers.add_attachment_with_options(request, options()).await.map(|r| {
                let r = r.into_owned();
                let verdict = if r.sha256_hex == sent { "MATCH" } else { "MISMATCH" };
                format!("server byte_count={} sha256={} {verdict}", r.byte_count, r.sha256_hex)
            })
        }
        ("list-tasks", _) => {
            let hosts = host::HostServiceClient::new(transport.clone(), config.clone());
            let request = host::ListTasksRequest::default();
            hosts.list_tasks_with_options(request, options()).await.map(|r| {
                let tasks: Vec<String> = (r.into_owned().tasks.iter())
                    .map(|t| format!("{}[{}]", t.task_id, t.state))
                    .collect();
                format!("tasks={}", tasks.join(","))
            })
        }
        ("unknown-field", _) => unknown_field(&transport, args).await,
        (other, _) => {
            eprintln!("proto-client: unknown subcommand {other}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };

    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    match outcome {
        Ok(detail) => {
            println!("{}: OK {detail} elapsed_ms={elapsed_ms:.1}", args.command);
            ExitCode::SUCCESS
        }
        Err(err) => {
            println!(
                "{}: FAILED code={} message={:?} elapsed_ms={elapsed_ms:.1}",
                args.command,
                err.code.as_str(),
                err.message.as_deref().unwrap_or("")
            );
            ExitCode::FAILURE
        }
    }
}

/// A NextTask request built by hand, so one field the schema does not have
/// (field 15, varint 1) can be appended to the encoded message. Sent through
/// the same transport as the generated client's calls.
async fn unknown_field<T>(transport: &T, args: &Args) -> Result<String, ConnectError>
where
    T: ClientTransport,
    <T::ResponseBody as http_body::Body>::Error: Into<Box<dyn Error + Send + Sync>>,
{
    let request = worker::NextTaskRequest { worker_id: "worker-7".into(), ..Default::default() };
    let mut body = request.encode_to_vec();
    body.extend_from_slice(&[15 << 3, 1]); // tag: field 15, wire type 0 (varint); value 1
    println!("unknown-field: request bytes (hex) {}", hex(&body));

    let base = args.base.to_string();
    let url = format!(
        "{}{}",
        base.trim_end_matches('/'),
        worker::WORKER_SERVICE_NEXT_TASK_SPEC.procedure
    );
    let http_request = http::Request::post(url)
        .header("content-type", "application/proto")
        .header("connect-protocol-version", "1")
        .header("authorization", format!("Bearer {}", args.token))
        .body(connectrpc::client::full_body(Bytes::from(body)))
        .map_err(|e| ConnectError::internal(e.to_string()))?;
    let response = (transport.send(http_request).await)
        .map_err(|e| ConnectError::unavailable(e.to_string()))?;
    let status = response.status();
    let bytes = (response.into_body().collect().await)
        .map_err(|e| ConnectError::unavailable(e.into().to_string()))?
        .to_bytes();
    if status.is_success() {
        let r = worker::NextTaskResponse::decode_from_slice(&bytes)
            .map_err(|e| ConnectError::internal(e.to_string()))?;
        return Ok(format!("ACCEPTED http={} task_id={:?}", status.as_u16(), r.task_id));
    }
    // Connect unary errors are a JSON object: {"code": "...", "message": "..."}.
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let field = |name: &str| {
        let rest = text.split(&format!("\"{name}\":\"")).nth(1)?;
        Some(rest.split('"').next()?.to_owned())
    };
    let code = field("code").and_then(|c| c.parse::<connectrpc::ErrorCode>().ok());
    println!("unknown-field: http={} body={text}", status.as_u16());
    Err(ConnectError::new(
        code.unwrap_or(connectrpc::ErrorCode::Unknown),
        field("message").unwrap_or(text),
    ))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
