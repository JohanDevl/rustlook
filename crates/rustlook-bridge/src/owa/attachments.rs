//! The content of an attachment: `GetAttachment`.
//!
//! Outlook Web itself downloads files from another host with a download token. Rustlook
//! asks the mailbox service instead, on the origin of the page, which answers with the
//! content inside JSON: no token is involved, and the content never touches the browser's
//! download machinery.

use base64::Engine as _;
use serde_json::{Value, json};

use crate::bridge::Bridge;
use crate::error::BridgeError;
use crate::owa::ews::{envelope, response_message};
use crate::owa::service_request;
use crate::request::Request;

/// Asks for the content of one attachment.
pub fn get_attachment_request(attachment_id: &str) -> Request {
    let body = json!({
        "AttachmentIds": [{"__type": "AttachmentId:#Exchange", "Id": attachment_id}],
    });
    service_request("GetAttachment", envelope("GetAttachment", body), true)
}

/// Reads the answer of [`get_attachment_request`]: the bytes of the file.
pub fn parse_attachment(answer: &Value) -> Result<Vec<u8>, BridgeError> {
    let attachment = response_message(answer)?
        .pointer("/Attachments/0")
        .ok_or_else(|| BridgeError::Decode("GetAttachment gave no attachment".into()))?;
    let content = attachment
        .get("Content")
        .and_then(Value::as_str)
        .ok_or_else(|| BridgeError::Decode("the attachment has no content".into()))?;
    base64::engine::general_purpose::STANDARD
        .decode(content)
        .map_err(|error| BridgeError::Decode(format!("attachment content: {error}")))
}

/// The bytes of an attachment.
pub async fn attachment(bridge: &dyn Bridge, attachment_id: &str) -> Result<Vec<u8>, BridgeError> {
    let answer = bridge.send(get_attachment_request(attachment_id)).await?;
    parse_attachment(&answer.body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_names_the_attachment_and_only_reads() {
        let request = get_attachment_request("ATTACHMENT");
        assert_eq!(request.headers["Action"], "GetAttachment");
        assert!(request.idempotent && request.with_session);
        let body = &request.body.as_ref().unwrap()["Body"];
        assert_eq!(body["__type"], "GetAttachmentRequest:#Exchange");
        assert_eq!(body["AttachmentIds"][0]["Id"], "ATTACHMENT");
    }

    #[test]
    fn the_content_comes_back_as_bytes() {
        let answer = json!({"Body": {"ResponseMessages": {"Items": [{
            "ResponseClass": "Success",
            "Attachments": [{"__type": "FileAttachment:#Exchange", "Name": "notes.txt", "Content": "Ym9uam91cg=="}]
        }]}}});
        assert_eq!(parse_attachment(&answer).unwrap(), b"bonjour");
    }

    #[test]
    fn a_missing_attachment_and_a_broken_answer_are_told_apart() {
        let gone = json!({"Body": {"ResponseMessages": {"Items": [
            {"ResponseClass": "Error", "ResponseCode": "ErrorInvalidAttachmentId", "MessageText": "The attachment Id is invalid."}
        ]}}});
        assert!(matches!(
            parse_attachment(&gone),
            Err(BridgeError::Service { code, .. }) if code == "ErrorInvalidAttachmentId"
        ));
        for broken in [
            json!({"Body": {"ResponseMessages": {"Items": [{"ResponseClass": "Success", "Attachments": []}]}}}),
            json!({"Body": {"ResponseMessages": {"Items": [{"ResponseClass": "Success", "Attachments": [{"Name": "x"}]}]}}}),
            json!({"Body": {"ResponseMessages": {"Items": [{"ResponseClass": "Success", "Attachments": [{"Content": "not base64!"}]}]}}}),
        ] {
            assert!(
                matches!(parse_attachment(&broken), Err(BridgeError::Decode(_))),
                "{broken}"
            );
        }
    }
}
