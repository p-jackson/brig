use tonic::metadata::MetadataMap;
use tonic::{Request, Status};

/// The version of the protocol this build speaks. It goes up on every change to the Worker half.
pub const PROTOCOL_VERSION: u32 = 1;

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
pub fn has_supported_protocol_version(metadata: &MetadataMap) -> bool {
    let mut values = metadata.get_all(PROTOCOL_VERSION_HEADER).iter();
    values
        .next()
        .is_some_and(|value| value.as_encoded_bytes() == PROTOCOL_VERSION.to_string().as_bytes())
        && values.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metadata(values: &[&'static str]) -> MetadataMap {
        let mut metadata = MetadataMap::new();
        for value in values {
            metadata.append(
                PROTOCOL_VERSION_HEADER,
                tonic::metadata::MetadataValue::from_static(value),
            );
        }
        metadata
    }

    #[test]
    fn a_request_carries_the_version_as_a_whole_number() {
        let request = send_protocol_version(Request::new(())).unwrap();
        let value = request.metadata().get(PROTOCOL_VERSION_HEADER).unwrap();
        assert_eq!(value.to_str().unwrap(), PROTOCOL_VERSION.to_string());
        assert!(has_supported_protocol_version(request.metadata()));
    }

    #[test]
    fn any_other_header_is_not_supported() {
        for values in [
            &[][..],
            &[""],
            &["0"],
            &["2"],
            &["01"],
            &["+1"],
            &["1.0"],
            &["1", "1"],
            &["1", "2"],
        ] {
            assert!(
                !has_supported_protocol_version(&metadata(values)),
                "{values:?}"
            );
        }
    }
}
