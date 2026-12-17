//! The photo of a person: `GetPersonaPhoto`, the call behind the pictures Outlook Web shows
//! next to a name. A person without one gets a tiny blank GIF, which is read as "no photo".

use base64::Engine as _;
use serde_json::Value;

use crate::bridge::Bridge;
use crate::error::BridgeError;
use crate::request::Request;

/// The side of the square photo asked for, in pixels: twice the largest avatar Rustlook
/// draws, for sharp pictures on high-density screens.
pub const PHOTO_SIZE: u32 = 96;

/// Below this many bytes, a picture is Outlook Web's blank stand-in, not a photo.
const SMALLEST_PHOTO: usize = 200;

/// Asks for the photo of `address`.
pub fn photo_request(address: &str) -> Request {
    let address: String = url::form_urlencoded::byte_serialize(address.trim().as_bytes()).collect();
    Request::get(format!(
        "/owa/service.svc/s/GetPersonaPhoto?email={address}&UA=0&size=HR{PHOTO_SIZE}x{PHOTO_SIZE}"
    ))
    .with_session()
    .binary()
    .label("GetPersonaPhoto")
}

/// Whether `bytes` are a picture of a kind a photo comes in: JPEG, PNG, GIF or WebP.
fn is_photo(bytes: &[u8]) -> bool {
    bytes.len() >= SMALLEST_PHOTO
        && (bytes.starts_with(&[0xFF, 0xD8, 0xFF])
            || bytes.starts_with(b"\x89PNG\r\n\x1a\n")
            || bytes.starts_with(b"GIF8")
            || (bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP")))
}

/// Reads the answer of [`photo_request`]: the bytes of the photo, or `None` when the person
/// has none.
pub fn parse_photo(answer: &Value) -> Result<Option<Vec<u8>>, BridgeError> {
    let content = answer
        .get("base64")
        .and_then(Value::as_str)
        .ok_or_else(|| BridgeError::Decode("GetPersonaPhoto gave no picture".into()))?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(content)
        .map_err(|error| BridgeError::Decode(format!("photo: {error}")))?;
    Ok(is_photo(&bytes).then_some(bytes))
}

/// The photo of `address`, `None` when the person has none or is not known to the
/// directory.
pub async fn photo(bridge: &dyn Bridge, address: &str) -> Result<Option<Vec<u8>>, BridgeError> {
    match bridge.send(photo_request(address)).await {
        Ok(answer) => parse_photo(&answer.body),
        Err(BridgeError::Http { status: 404, .. }) => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn answer(bytes: &[u8]) -> Value {
        json!({"type": "image/jpeg", "base64": base64::engine::general_purpose::STANDARD.encode(bytes)})
    }

    #[test]
    fn the_request_reads_bytes_with_the_session_and_escapes_the_address() {
        let request = photo_request(" ada+news@example.com ");
        assert_eq!(
            request.url,
            "/owa/service.svc/s/GetPersonaPhoto?email=ada%2Bnews%40example.com&UA=0&size=HR96x96"
        );
        assert!(request.binary && request.with_session && request.idempotent);
        assert!(request.check_url().is_ok());
        assert_eq!(request.label, "GetPersonaPhoto");
    }

    #[test]
    fn a_photo_comes_back_as_its_bytes() {
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0];
        jpeg.resize(1200, 7);
        assert_eq!(parse_photo(&answer(&jpeg)).unwrap(), Some(jpeg));
    }

    #[test]
    fn the_blank_stand_in_and_what_is_no_picture_are_no_photo() {
        let mut blank_gif = b"GIF89a\x01\x00\x01\x00".to_vec();
        blank_gif.resize(42, 0);
        assert_eq!(parse_photo(&answer(&blank_gif)).unwrap(), None);
        let html = "<html>".repeat(100);
        assert_eq!(parse_photo(&answer(html.as_bytes())).unwrap(), None);
        assert!(parse_photo(&json!("<html>oops</html>")).is_err());
    }
}
