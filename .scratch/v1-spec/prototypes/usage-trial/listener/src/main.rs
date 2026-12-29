//! Throwaway OTLP listener for the Usage trial.
//!
//!   usage-listener serve <http-addr> <grpc-addr> <log-file>
//!   usage-listener sample <file>          write a protobuf metrics export, for a curl rehearsal
//!   usage-listener sample-grpc <url>      send the same export over gRPC
//!
//! Every export is decoded and appended to the log file as one JSON line.

use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    Router,
    body::Bytes,
    extract::{ConnectInfo, DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode, Uri, Version, header},
    response::IntoResponse,
    routing::post,
};
use opentelemetry_proto::tonic::{
    collector::{
        logs::v1::{
            ExportLogsServiceRequest, ExportLogsServiceResponse,
            logs_service_server::{LogsService, LogsServiceServer},
        },
        metrics::v1::{
            ExportMetricsServiceRequest, ExportMetricsServiceResponse,
            metrics_service_client::MetricsServiceClient,
            metrics_service_server::{MetricsService, MetricsServiceServer},
        },
        trace::v1::{
            ExportTraceServiceRequest, ExportTraceServiceResponse,
            trace_service_server::{TraceService, TraceServiceServer},
        },
    },
    common::v1::{AnyValue, KeyValue, any_value::Value as Any},
    metrics::v1::{
        Metric, NumberDataPoint, ResourceMetrics, ScopeMetrics, Sum, metric::Data,
        number_data_point::Value as Num,
    },
    resource::v1::Resource,
};
use prost::Message;
use serde_json::{Value, json};

#[derive(Clone)]
struct Sink(Arc<Mutex<File>>);

impl Sink {
    fn write(&self, mut line: Value) {
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        line["recv_unix_ms"] = json!(ms);
        let mut file = self.0.lock().expect("log lock");
        let _ = writeln!(file, "{line}");
        let _ = file.flush();
        eprintln!(
            "{ms} {} {} host={} peer={} len={}",
            line["transport"].as_str().unwrap_or(""),
            line["signal"].as_str().unwrap_or(""),
            line["host"].as_str().unwrap_or("-"),
            line["peer"].as_str().unwrap_or("-"),
            line["body_len"],
        );
    }
}

fn head(headers: &HeaderMap, name: &str) -> Value {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map_or(Value::Null, |v| json!(v))
}

async fn ingest(
    State(sink): State<Sink>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    version: Version,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    let signal = uri.path().trim_start_matches("/v1/").to_owned();
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let gzip = headers
        .get(header::CONTENT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("gzip"));
    let raw = if gzip {
        let mut out = Vec::new();
        let _ = flate2::read::GzDecoder::new(&body[..]).read_to_end(&mut out);
        out
    } else {
        body.to_vec()
    };
    let is_json = content_type.starts_with("application/json");
    let payload = if is_json {
        serde_json::from_slice::<Value>(&raw).unwrap_or_else(|e| json!({"json_error": e.to_string()}))
    } else {
        let decoded = match signal.as_str() {
            "metrics" => ExportMetricsServiceRequest::decode(&raw[..]).map(|m| serde_json::to_value(m)),
            "logs" => ExportLogsServiceRequest::decode(&raw[..]).map(|m| serde_json::to_value(m)),
            "traces" => ExportTraceServiceRequest::decode(&raw[..]).map(|m| serde_json::to_value(m)),
            _ => Ok(Ok(json!({"unknown_path": uri.path()}))),
        };
        match decoded {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => json!({"serde_error": e.to_string()}),
            Err(e) => json!({"decode_error": e.to_string()}),
        }
    };
    let all_headers: serde_json::Map<String, Value> = headers
        .iter()
        .map(|(k, v)| (k.to_string(), json!(v.to_str().unwrap_or("<bytes>"))))
        .collect();
    sink.write(json!({
        "transport": "http",
        "signal": signal,
        "http_version": format!("{version:?}"),
        "host": head(&headers, "host"),
        "peer": peer.to_string(),
        "content_type": content_type,
        "gzip": gzip,
        "headers": all_headers,
        "body_len": body.len(),
        "payload": payload,
    }));
    if is_json {
        (StatusCode::OK, [(header::CONTENT_TYPE, "application/json")], "{}".to_owned())
    } else {
        (StatusCode::OK, [(header::CONTENT_TYPE, "application/x-protobuf")], String::new())
    }
}

struct Grpc(Sink);

impl Grpc {
    fn record<T: serde::Serialize + Message>(&self, signal: &str, request: &tonic::Request<T>) {
        let meta: serde_json::Map<String, Value> = request
            .metadata()
            .iter()
            .filter_map(|kv| match kv {
                tonic::metadata::KeyAndValueRef::Ascii(k, v) => {
                    Some((k.to_string(), json!(v.to_str().unwrap_or("<bytes>"))))
                }
                tonic::metadata::KeyAndValueRef::Binary(..) => None,
            })
            .collect();
        self.0.write(json!({
            "transport": "grpc",
            "signal": signal,
            "peer": request.remote_addr().map(|a| a.to_string()),
            "headers": meta,
            "body_len": request.get_ref().encoded_len(),
            "payload": serde_json::to_value(request.get_ref()).unwrap_or(Value::Null),
        }));
    }
}

#[tonic::async_trait]
impl MetricsService for Grpc {
    async fn export(
        &self,
        request: tonic::Request<ExportMetricsServiceRequest>,
    ) -> Result<tonic::Response<ExportMetricsServiceResponse>, tonic::Status> {
        self.record("metrics", &request);
        Ok(tonic::Response::new(ExportMetricsServiceResponse::default()))
    }
}

#[tonic::async_trait]
impl LogsService for Grpc {
    async fn export(
        &self,
        request: tonic::Request<ExportLogsServiceRequest>,
    ) -> Result<tonic::Response<ExportLogsServiceResponse>, tonic::Status> {
        self.record("logs", &request);
        Ok(tonic::Response::new(ExportLogsServiceResponse::default()))
    }
}

#[tonic::async_trait]
impl TraceService for Grpc {
    async fn export(
        &self,
        request: tonic::Request<ExportTraceServiceRequest>,
    ) -> Result<tonic::Response<ExportTraceServiceResponse>, tonic::Status> {
        self.record("traces", &request);
        Ok(tonic::Response::new(ExportTraceServiceResponse::default()))
    }
}

fn sample() -> ExportMetricsServiceRequest {
    let text = |key: &str, value: &str| KeyValue {
        key: key.to_owned(),
        value: Some(AnyValue { value: Some(Any::StringValue(value.to_owned())) }),
        ..Default::default()
    };
    ExportMetricsServiceRequest {
        resource_metrics: vec![ResourceMetrics {
            resource: Some(Resource {
                attributes: vec![text("service.name", "rehearsal")],
                ..Default::default()
            }),
            scope_metrics: vec![ScopeMetrics {
                metrics: vec![Metric {
                    name: "claude_code.token.usage".to_owned(),
                    unit: "tokens".to_owned(),
                    data: Some(Data::Sum(Sum {
                        data_points: vec![NumberDataPoint {
                            attributes: vec![text("type", "input")],
                            value: Some(Num::AsDouble(42.0)),
                            ..Default::default()
                        }],
                        ..Default::default()
                    })),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        }],
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("serve") => {
            let http: SocketAddr = args[2].parse()?;
            let grpc: SocketAddr = args[3].parse()?;
            let file = OpenOptions::new().create(true).append(true).open(&args[4])?;
            let sink = Sink(Arc::new(Mutex::new(file)));
            let app = Router::new()
                .route("/v1/{signal}", post(ingest))
                .layer(DefaultBodyLimit::max(64 << 20))
                .with_state(sink.clone());
            let listener = tokio::net::TcpListener::bind(http).await?;
            eprintln!("http on {http}, grpc on {grpc}");
            let web = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>());
            let rpc = tonic::transport::Server::builder()
                .add_service(MetricsServiceServer::new(Grpc(sink.clone())))
                .add_service(LogsServiceServer::new(Grpc(sink.clone())))
                .add_service(TraceServiceServer::new(Grpc(sink)))
                .serve(grpc);
            tokio::select! {
                r = web => r?,
                r = rpc => r?,
            }
        }
        Some("sample") => std::fs::write(&args[2], sample().encode_to_vec())?,
        Some("sample-grpc") => {
            let mut client = MetricsServiceClient::connect(args[2].clone()).await?;
            client.export(sample()).await?;
            println!("grpc export accepted");
        }
        _ => eprintln!("usage: serve <http-addr> <grpc-addr> <log-file> | sample <file> | sample-grpc <url>"),
    }
    Ok(())
}
