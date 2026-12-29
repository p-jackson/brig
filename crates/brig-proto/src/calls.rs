const WORKER_CALLS: &[&str] = include!(concat!(env!("OUT_DIR"), "/worker_calls.rs"));

/// Whether a request's path is that of a call in the Worker half.
#[must_use]
pub fn is_worker_call(path: &str) -> bool {
    WORKER_CALLS.contains(&path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_exact_path_of_a_worker_call_is_one() {
        assert!(is_worker_call("/brig.worker.v1.WorkerService/Hello"));
        let upload = "/brig.worker.v1.AttachmentService/AddAttachment";
        assert!(is_worker_call(upload));
        for path in [
            "",
            "/",
            "/brig.worker.v1.WorkerService/hello",
            "/brig.worker.v1.WorkerService/Hello/",
            "/brig.worker.v1.WorkerService/Goodbye",
            "/brig.worker.v1.WorkerService/AddAttachment",
            "/brig.host.v1.HostService/GetStatus",
        ] {
            assert!(!is_worker_call(path), "{path}");
        }
    }
}
