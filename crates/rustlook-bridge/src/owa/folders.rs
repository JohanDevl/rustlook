//! The folder tree: `FindFolder`.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::bridge::Bridge;
use crate::error::BridgeError;
use crate::owa::ews::{distinguished_folder, envelope, property, response_message};
use crate::owa::service_request;
use crate::request::Request;

/// More folders than any mailbox has: the tree comes in one call.
const MAX_FOLDERS: u32 = 10_000;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawId {
    id: String,
    #[serde(default)]
    change_key: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawFolder {
    #[serde(rename = "__type", default)]
    kind: String,
    folder_id: RawId,
    #[serde(default)]
    parent_folder_id: Option<RawId>,
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    distinguished_folder_id: Option<String>,
    #[serde(default)]
    folder_class: Option<String>,
    #[serde(default)]
    total_count: i64,
    #[serde(default)]
    unread_count: i64,
}

/// A folder as Outlook Web describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub id: String,
    pub change_key: Option<String>,
    pub parent_id: Option<String>,
    pub display_name: String,
    /// The well-known name of the folder, e.g. `inbox`, `sentitems`, `deleteditems`.
    pub distinguished: Option<String>,
    /// The kind of items it holds, e.g. `IPF.Note` for mail.
    pub class: Option<String>,
    pub total_count: i64,
    pub unread_count: i64,
    /// Whether it is a plain folder, as opposed to a calendar, contacts or tasks folder.
    pub is_plain: bool,
}

impl Folder {
    /// Whether the folder holds mail. A folder without class holds mail too.
    pub fn holds_mail(&self) -> bool {
        self.is_plain
            && self
                .class
                .as_deref()
                .is_none_or(|class| class == "IPF.Note" || class.starts_with("IPF.Note."))
    }
}

impl From<RawFolder> for Folder {
    fn from(raw: RawFolder) -> Self {
        Folder {
            id: raw.folder_id.id,
            change_key: raw.folder_id.change_key,
            parent_id: raw.parent_folder_id.map(|parent| parent.id),
            display_name: raw.display_name,
            distinguished: raw
                .distinguished_folder_id
                .filter(|name| !name.is_empty())
                .map(|name| name.to_lowercase()),
            class: raw.folder_class.filter(|class| !class.is_empty()),
            total_count: raw.total_count,
            unread_count: raw.unread_count,
            is_plain: raw.kind == "Folder:#Exchange",
        }
    }
}

/// The whole tree under the top of the mailbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderTree {
    /// The id of the top of the mailbox, the parent of the top-level folders.
    pub root_id: String,
    /// Every folder below the root, of every kind, in the order of the server.
    pub folders: Vec<Folder>,
}

/// Asks for every folder under the top of the mailbox, with names, parents and counters.
pub fn find_folders_request() -> Request {
    let properties = [
        "FolderDisplayName",
        "ParentFolderId",
        "DistinguishedFolderId",
        "FolderClass",
        "TotalCount",
        "UnreadCount",
    ];
    let body = json!({
        "FolderShape": {
            "__type": "FolderResponseShape:#Exchange",
            "BaseShape": "IdOnly",
            "AdditionalProperties": properties.map(property),
        },
        "Paging": {
            "__type": "IndexedPageView:#Exchange",
            "BasePoint": "Beginning",
            "Offset": 0,
            "MaxEntriesReturned": MAX_FOLDERS,
        },
        "ParentFolderIds": [distinguished_folder("msgfolderroot")],
        "ReturnParentFolder": true,
        "Traversal": "Deep",
    });
    service_request("FindFolder", envelope("FindFolder", body), true)
}

/// Reads the answer of [`find_folders_request`].
pub fn parse_folders(answer: &Value) -> Result<FolderTree, BridgeError> {
    let root = response_message(answer)?
        .get("RootFolder")
        .filter(|root| root.is_object())
        .ok_or_else(|| BridgeError::Decode("FindFolder gave no root folder".into()))?;
    let decode = |value: &Value| {
        serde_json::from_value::<RawFolder>(value.clone())
            .map(Folder::from)
            .map_err(|error| BridgeError::Decode(format!("folder: {error}")))
    };
    let root_id = root
        .pointer("/ParentFolder/FolderId/Id")
        .and_then(Value::as_str)
        .ok_or_else(|| BridgeError::Decode("FindFolder gave no parent folder".into()))?
        .to_owned();
    let folders = root
        .get("Folders")
        .and_then(Value::as_array)
        .map(|folders| folders.iter().map(decode).collect::<Result<Vec<_>, _>>())
        .transpose()?
        .unwrap_or_default();
    Ok(FolderTree { root_id, folders })
}

/// The folder tree of the mailbox.
pub async fn folders(bridge: &dyn Bridge) -> Result<FolderTree, BridgeError> {
    let answer = bridge.send(find_folders_request()).await?;
    parse_folders(&answer.body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::MockBridge;
    use crate::owa::tests::fixture;
    use crate::request::Response;

    #[test]
    fn the_request_asks_for_the_whole_tree_with_names_and_counters() {
        let request = find_folders_request();
        assert_eq!(request.headers["Action"], "FindFolder");
        assert!(request.idempotent && request.with_session);
        let body = &request.body.as_ref().unwrap()["Body"];
        assert_eq!(body["__type"], "FindFolderRequest:#Exchange");
        assert_eq!(body["Traversal"], "Deep");
        assert_eq!(body["ParentFolderIds"][0]["Id"], "msgfolderroot");
        let asked: Vec<&str> = body["FolderShape"]["AdditionalProperties"]
            .as_array()
            .unwrap()
            .iter()
            .map(|property| property["FieldURI"].as_str().unwrap())
            .collect();
        assert!(
            asked.contains(&"FolderDisplayName") && asked.contains(&"UnreadCount"),
            "{asked:?}"
        );
    }

    #[test]
    fn the_tree_is_read_with_names_parents_kinds_and_counters() {
        let tree = parse_folders(&fixture("find-folder.json")).unwrap();
        assert_eq!(tree.folders.len(), 18);
        let inbox = &tree.folders[0];
        assert_eq!(inbox.display_name, "Boîte de réception");
        assert_eq!(inbox.distinguished.as_deref(), Some("inbox"));
        assert_eq!(inbox.parent_id.as_deref(), Some(tree.root_id.as_str()));
        assert_eq!((inbox.total_count, inbox.unread_count), (1240, 3));
        assert!(inbox.holds_mail());
        let child = &tree.folders[1];
        assert_eq!(child.parent_id.as_deref(), Some(inbox.id.as_str()));
        assert_eq!(child.distinguished, None);
    }

    #[test]
    fn calendars_contacts_and_tasks_are_not_mail_folders() {
        let tree = parse_folders(&fixture("find-folder.json")).unwrap();
        let mail: Vec<&str> = tree
            .folders
            .iter()
            .filter(|folder| folder.holds_mail())
            .map(|folder| folder.display_name.as_str())
            .collect();
        for not_mail in ["Calendrier", "Contacts", "Notes", "Tâches"] {
            assert!(!mail.contains(&not_mail), "{not_mail}");
        }
        for is_mail in [
            "Archive",
            "Clients",
            "Sans classe",
            "Historique des conversations",
        ] {
            assert!(mail.contains(&is_mail), "{is_mail}");
        }
    }

    #[tokio::test]
    async fn folders_sends_the_request_and_reads_the_answer() {
        let bridge = MockBridge::new(|request| {
            assert_eq!(request.label, "FindFolder");
            Ok(Response::ok(fixture("find-folder.json")))
        });
        let tree = folders(&bridge).await.unwrap();
        assert_eq!(tree.folders.len(), 18);
    }

    #[test]
    fn a_refused_call_and_a_changed_shape_are_told_apart() {
        let refused = parse_folders(&fixture("find-item-error.json")).unwrap_err();
        assert!(matches!(refused, BridgeError::Service { .. }), "{refused}");
        let changed = parse_folders(&json!({"Body": {"ResponseMessages": {"Items": [
            {"ResponseClass": "Success", "RootFolder": {"Folders": [{"NoFolderId": true}], "ParentFolder": {"FolderId": {"Id": "root"}}}}
        ]}}}))
        .unwrap_err();
        assert!(matches!(changed, BridgeError::Decode(_)), "{changed}");
    }
}
