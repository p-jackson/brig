const WORKER_CALLS: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/worker_calls.rs"));

/// The path of the one call a Worker's port takes that is not in the Worker half: OpenTelemetry's
/// `Export`, which brings Usage.
pub const EXPORT_PATH: &str = "/opentelemetry.proto.collector.logs.v1.LogsService/Export";

/// The name of the call at [`EXPORT_PATH`].
pub const EXPORT_CALL: &str = "Export";

/// The name of the call in the Worker half that a request's path is for. None when it is for no
/// such call.
///
/// The name is one of a fixed list and never a part of the path.
#[must_use]
pub fn worker_call_name(path: &str) -> Option<&'static str> {
    WORKER_CALLS
        .iter()
        .find(|(known, _)| *known == path)
        .map(|(_, name)| *name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_exact_path_of_a_worker_call_has_a_name() {
        let hello = "/brig.worker.v1.WorkerService/Hello";
        assert_eq!(worker_call_name(hello), Some("Hello"));
        let upload = "/brig.worker.v1.AttachmentService/AddAttachment";
        assert_eq!(worker_call_name(upload), Some("AddAttachment"));
        for path in [
            "",
            "/",
            "/brig.worker.v1.WorkerService/hello",
            "/brig.worker.v1.WorkerService/Hello/",
            "/brig.worker.v1.WorkerService/Goodbye",
            "/brig.worker.v1.WorkerService/AddAttachment",
            "/brig.host.v1.HostService/GetStatus",
            EXPORT_PATH,
        ] {
            assert_eq!(worker_call_name(path), None, "{path}");
        }
    }
}
