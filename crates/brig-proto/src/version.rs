use tonic::codegen::http::HeaderMap;
use tonic::{Request, Status};

/// The version of the protocol this build speaks. It goes up on every change to the Worker half.
pub const PROTOCOL_VERSION: u32 = 5;

/// The request header that carries [`PROTOCOL_VERSION`] with every call.
pub const PROTOCOL_VERSION_HEADER: &str = "brig-protocol-version";

/// Adds the protocol version to a request. A client takes it as its interceptor.
pub fn send_protocol_version(mut request: Request<()>) -> Result<Request<()>, Status> {
    request
        .metadata_mut()
        .insert(PROTOCOL_VERSION_HEADER, PROTOCOL_VERSION.into());
    Ok(request)
}

/// Whether a request names exactly one protocol version, and it is the one this build speaks.
#[must_use]
pub fn has_supported_protocol_version(headers: &HeaderMap) -> bool {
    let mut values = headers.get_all(PROTOCOL_VERSION_HEADER).iter();
    values
        .next()
        .is_some_and(|value| value.as_bytes() == PROTOCOL_VERSION.to_string().as_bytes())
        && values.next().is_none()
}

#[cfg(test)]
mod tests {
    use tonic::codegen::http::HeaderValue;

    use super::*;

    fn headers(values: &[&'static str]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append(PROTOCOL_VERSION_HEADER, HeaderValue::from_static(value));
        }
        headers
    }

    #[test]
    fn a_request_carries_the_version_as_a_whole_number() {
        let request = send_protocol_version(Request::new(())).unwrap();
        let value = request.metadata().get(PROTOCOL_VERSION_HEADER).unwrap();
        assert_eq!(value.to_str().unwrap(), PROTOCOL_VERSION.to_string());
        assert!(has_supported_protocol_version(request.metadata().as_ref()));
    }

    #[test]
    fn any_other_header_is_not_supported() {
        for values in [
            &[][..],
            &[""],
            &["0"],
            &["1"],
            &["3"],
            &["4"],
            &["6"],
            &["05"],
            &["+5"],
            &["5.0"],
            &["5", "5"],
            &["5", "6"],
        ] {
            assert!(
                !has_supported_protocol_version(&headers(values)),
                "{values:?}"
            );
        }
    }
}
