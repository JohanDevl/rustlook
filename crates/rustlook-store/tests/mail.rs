//! The mail cache: accounts, folders, messages, bodies, search and outbox.

use rustlook_store::{
    FolderKind, HIGHLIGHT_END, HIGHLIGHT_START, Importance, Meeting, MessageKind, NewAttachment,
    NewFolder, NewMessage, OutboxState, Recipient, SearchQuery, Standing, Store, StoreError,
};

const DAY: i64 = 86_400_000;
/// 2026-12-01T00:00:00Z
const DECEMBER: i64 = 1_796_083_200_000;

fn folder(remote_id: &str, name: &str, kind: FolderKind) -> NewFolder {
    NewFolder {
        remote_id: remote_id.into(),
        name: name.into(),
        kind,
        ..NewFolder::default()
    }
}

fn message(remote_id: &str, subject: &str, received_at: i64) -> NewMessage {
    NewMessage {
        remote_id: remote_id.into(),
        conversation_id: Some(format!("conv-{remote_id}")),
        sender: Recipient::new("Ada Lovelace", "ada@example.com"),
        to: vec![Recipient::new("Grace Hopper", "grace@example.com")],
        subject: subject.into(),
        preview: format!("Preview of {subject}"),
        received_at: Some(received_at),
        ..NewMessage::default()
    }
}

struct Mailbox {
    store: Store,
    account: i64,
    inbox: i64,
    archive: i64,
}

fn mailbox() -> Mailbox {
    let store = Store::open_in_memory().unwrap();
    let account = store.upsert_account("Me@Example.com", "Me").unwrap().id;
    let folders = store
        .replace_folders(
            account,
            &[
                folder("f-inbox", "Inbox", FolderKind::Inbox),
                folder("f-sent", "Sent Items", FolderKind::Sent),
                folder("f-archive", "Archive", FolderKind::Archive),
                folder("f-projects", "Projects", FolderKind::Custom),
            ],
        )
        .unwrap();
    Mailbox {
        account,
        inbox: folders[0].id,
        archive: folders[2].id,
        store,
    }
}

fn search(mailbox: &Mailbox, text: &str) -> Vec<String> {
    mailbox
        .store
        .search(mailbox.account, None, &SearchQuery::parse(text, 0), 50)
        .unwrap()
        .into_iter()
        .map(|hit| hit.message.remote_id)
        .collect()
}

#[test]
fn an_account_is_added_once_and_its_name_follows_the_server() {
    let store = Store::open_in_memory().unwrap();
    let first = store.upsert_account("Ada@Example.com", "Ada").unwrap();
    let again = store
        .upsert_account(" ada@example.com ", "Ada Lovelace")
        .unwrap();
    assert_eq!(first.id, again.id);
    assert_eq!(again.address, "ada@example.com");
    assert_eq!(again.display_name, "Ada Lovelace");
    assert_eq!(again.session_state, "signed_out");
    store.set_session_state(first.id, "signed_in").unwrap();
    assert_eq!(store.accounts().unwrap().len(), 1);
    assert_eq!(
        store.account(first.id).unwrap().unwrap().session_state,
        "signed_in"
    );
    assert_eq!(store.account(999).unwrap(), None);
}

#[test]
fn folders_keep_the_order_of_the_server_and_are_found_by_kind() {
    let mailbox = mailbox();
    let names: Vec<String> = mailbox
        .store
        .folders(mailbox.account)
        .unwrap()
        .into_iter()
        .map(|folder| folder.name)
        .collect();
    assert_eq!(names, ["Inbox", "Sent Items", "Archive", "Projects"]);
    let sent = mailbox
        .store
        .folder_by_kind(mailbox.account, FolderKind::Sent)
        .unwrap()
        .unwrap();
    assert_eq!(sent.remote_id, "f-sent");
    assert_eq!(
        mailbox
            .store
            .folder_by_kind(mailbox.account, FolderKind::Junk)
            .unwrap(),
        None
    );
    let by_remote = mailbox
        .store
        .folder_by_remote_id(mailbox.account, "f-projects")
        .unwrap()
        .unwrap();
    assert_eq!(by_remote.kind, FolderKind::Custom);
}

#[test]
fn a_folder_sync_renames_reorders_keeps_cursors_and_drops_what_is_gone() {
    let mailbox = mailbox();
    mailbox
        .store
        .set_folder_sync(mailbox.inbox, Some("cursor-1"), 42)
        .unwrap();
    mailbox
        .store
        .upsert_messages(
            mailbox.archive,
            &[message("m1", "Archived budget", DECEMBER)],
        )
        .unwrap();
    assert_eq!(search(&mailbox, "budget"), ["m1"]);

    let mut inbox = folder("f-inbox", "Boîte de réception", FolderKind::Inbox);
    inbox.unread_count = 3;
    inbox.total_count = 10;
    let folders = mailbox
        .store
        .replace_folders(
            mailbox.account,
            &[folder("f-new", "New", FolderKind::Custom), inbox],
        )
        .unwrap();
    assert_eq!(folders.len(), 2);
    assert_eq!(folders[0].name, "New");
    assert_eq!(folders[1].id, mailbox.inbox, "the same row, not a new one");
    assert_eq!(folders[1].name, "Boîte de réception");
    assert_eq!(folders[1].unread_count, 3);
    assert_eq!(folders[1].sync_cursor.as_deref(), Some("cursor-1"));
    assert_eq!(folders[1].synced_at, Some(42));
    // The archive is gone, with its messages and their search rows.
    assert_eq!(mailbox.store.folder(mailbox.archive).unwrap(), None);
    assert_eq!(
        mailbox
            .store
            .message_by_remote_id(mailbox.account, "m1")
            .unwrap(),
        None
    );
    assert!(search(&mailbox, "budget").is_empty());
}

#[test]
fn messages_come_back_newest_first_in_pages() {
    let mailbox = mailbox();
    let batch: Vec<NewMessage> = (0..25)
        .map(|index| {
            message(
                &format!("m{index:02}"),
                &format!("Subject {index}"),
                DECEMBER + index * 1000,
            )
        })
        .collect();
    let stats = mailbox
        .store
        .upsert_messages(mailbox.inbox, &batch)
        .unwrap();
    assert_eq!((stats.inserted, stats.updated), (25, 0));
    assert_eq!(mailbox.store.count_messages(mailbox.inbox).unwrap(), 25);

    let first = mailbox
        .store
        .messages_in_folder(mailbox.inbox, 10, 0)
        .unwrap();
    let third = mailbox
        .store
        .messages_in_folder(mailbox.inbox, 10, 20)
        .unwrap();
    assert_eq!(first.len(), 10);
    assert_eq!(first[0].remote_id, "m24");
    assert_eq!(first[9].remote_id, "m15");
    assert_eq!(third.len(), 5);
    assert_eq!(third[4].remote_id, "m00");
}

#[test]
fn a_message_round_trips_with_all_its_fields() {
    let mailbox = mailbox();
    let new = NewMessage {
        remote_id: "m1".into(),
        conversation_id: Some("c1".into()),
        sender: Recipient::new("Ada Lovelace", "ada@example.com"),
        to: vec![
            Recipient::new("Grace", "grace@example.com"),
            Recipient::new("", "team@example.com"),
        ],
        cc: vec![Recipient::new("Alan", "alan@example.com")],
        bcc: vec![Recipient::new("Me", "me@example.com")],
        subject: "Réunion décalée".into(),
        preview: "On se voit mardi".into(),
        received_at: Some(DECEMBER),
        sent_at: Some(DECEMBER - 1000),
        is_read: true,
        is_flagged: true,
        is_draft: false,
        importance: Importance::High,
        categories: vec!["Projet".into(), "Urgent".into()],
        has_attachments: true,
        size: 12_345,
        change_key: Some("ck1".into()),
        sender_internal: true,
        kind: Some(MessageKind::Invitation),
    };
    mailbox
        .store
        .upsert_messages(mailbox.inbox, std::slice::from_ref(&new))
        .unwrap();
    let cached = mailbox
        .store
        .message_by_remote_id(mailbox.account, "m1")
        .unwrap()
        .unwrap();
    assert_eq!(cached.folder_id, mailbox.inbox);
    assert_eq!(cached.account_id, mailbox.account);
    assert_eq!(cached.conversation_id, new.conversation_id);
    assert_eq!(cached.sender, new.sender);
    assert_eq!(cached.to, new.to);
    assert_eq!(cached.cc, new.cc);
    assert_eq!(cached.bcc, new.bcc);
    assert_eq!(cached.subject, new.subject);
    assert_eq!(cached.preview, new.preview);
    assert_eq!(cached.received_at, new.received_at);
    assert_eq!(cached.sent_at, new.sent_at);
    assert!(cached.is_read && cached.is_flagged && !cached.is_draft && cached.has_attachments);
    assert_eq!(cached.importance, Importance::High);
    assert_eq!(cached.categories, new.categories);
    assert_eq!(cached.size, 12_345);
    assert_eq!(cached.change_key.as_deref(), Some("ck1"));
    assert!(!cached.has_body);
    assert!(cached.sender_internal);
    assert_eq!(cached.kind, Some(MessageKind::Invitation));
    assert_eq!(mailbox.store.message(cached.id).unwrap().unwrap(), cached);
}

#[test]
fn a_second_sync_updates_in_place_and_keeps_the_body() {
    let mailbox = mailbox();
    mailbox
        .store
        .upsert_messages(mailbox.inbox, &[message("m1", "First subject", DECEMBER)])
        .unwrap();
    let id = mailbox
        .store
        .messages_in_folder(mailbox.inbox, 10, 0)
        .unwrap()[0]
        .id;
    mailbox
        .store
        .set_body(id, "<p>Hello <b>world</b></p>", "Hello world")
        .unwrap();

    let mut changed = message("m1", "Second subject", DECEMBER);
    changed.is_read = true;
    changed.change_key = Some("ck2".into());
    let stats = mailbox
        .store
        .upsert_messages(mailbox.archive, &[changed])
        .unwrap();
    assert_eq!((stats.inserted, stats.updated), (0, 1));

    let cached = mailbox.store.message(id).unwrap().unwrap();
    assert_eq!(cached.subject, "Second subject");
    assert_eq!(cached.folder_id, mailbox.archive, "the server moved it");
    assert!(cached.is_read && cached.has_body);
    let body = mailbox.store.body(id).unwrap().unwrap();
    assert_eq!(body.html, "<p>Hello <b>world</b></p>");
    assert_eq!(body.text, "Hello world");
    assert!(body.fetched_at > 0);
    assert_eq!(mailbox.store.count_messages(mailbox.inbox).unwrap(), 0);
}

#[test]
fn the_recipients_of_an_opened_message_survive_the_next_sync() {
    let mailbox = mailbox();
    let mut listed = message("m1", "Team update", DECEMBER);
    listed.to = vec![Recipient::new("Grace Hopper", "")];
    mailbox
        .store
        .upsert_messages(mailbox.inbox, &[listed.clone()])
        .unwrap();
    let id = mailbox
        .store
        .messages_in_folder(mailbox.inbox, 1, 0)
        .unwrap()[0]
        .id;

    // Opening it brings the body and the full recipients.
    mailbox.store.set_body(id, "<p>Hello</p>", "Hello").unwrap();
    let to = [Recipient::new("Grace Hopper", "grace@example.com")];
    let cc = [Recipient::new("Alan Turing", "alan@example.com")];
    mailbox.store.set_recipients(id, &to, &cc, &[]).unwrap();
    assert_eq!(search(&mailbox, "to:alan@example.com"), ["m1"]);

    // The list syncs again with display names only: the full recipients stay.
    mailbox
        .store
        .upsert_messages(mailbox.inbox, &[listed])
        .unwrap();
    let cached = mailbox.store.message(id).unwrap().unwrap();
    assert_eq!(cached.to, to);
    assert_eq!(cached.cc, cc);
}

#[test]
fn the_styled_body_is_kept_beside_the_plain_one_and_goes_with_it() {
    let mailbox = mailbox();
    mailbox
        .store
        .upsert_messages(mailbox.inbox, &[message("m1", "Newsletter", DECEMBER)])
        .unwrap();
    let id = mailbox
        .store
        .messages_in_folder(mailbox.inbox, 1, 0)
        .unwrap()[0]
        .id;
    // Nothing to style before there is a body.
    mailbox
        .store
        .set_rich_body(id, "<p style=\"color:red\">x</p>")
        .unwrap();
    assert!(mailbox.store.body(id).unwrap().is_none());

    mailbox.store.set_body(id, "<p>Hello</p>", "Hello").unwrap();
    assert_eq!(mailbox.store.body(id).unwrap().unwrap().rich, None);
    mailbox
        .store
        .set_rich_body(id, "<p style=\"color:red\">Hello</p>")
        .unwrap();
    let body = mailbox.store.body(id).unwrap().unwrap();
    assert_eq!(body.html, "<p>Hello</p>");
    assert_eq!(
        body.rich.as_deref(),
        Some("<p style=\"color:red\">Hello</p>")
    );

    // A new plain body makes the styled one stale: it goes.
    mailbox
        .store
        .set_body(id, "<p>Changed</p>", "Changed")
        .unwrap();
    assert_eq!(mailbox.store.body(id).unwrap().unwrap().rich, None);
}

#[test]
fn an_edited_draft_loses_its_stale_body() {
    let mailbox = mailbox();
    let mut draft = message("d1", "Draft", DECEMBER);
    draft.is_draft = true;
    draft.change_key = Some("ck1".into());
    mailbox
        .store
        .upsert_messages(mailbox.inbox, &[draft.clone()])
        .unwrap();
    let id = mailbox
        .store
        .messages_in_folder(mailbox.inbox, 1, 0)
        .unwrap()[0]
        .id;
    mailbox.store.set_body(id, "<p>old</p>", "old").unwrap();

    mailbox
        .store
        .upsert_messages(mailbox.inbox, &[draft.clone()])
        .unwrap();
    assert!(
        mailbox.store.body(id).unwrap().is_some(),
        "same change key, same body"
    );

    draft.change_key = Some("ck2".into());
    mailbox
        .store
        .upsert_messages(mailbox.inbox, &[draft])
        .unwrap();
    assert_eq!(mailbox.store.body(id).unwrap(), None);
}

#[test]
fn messages_cannot_go_into_a_folder_that_does_not_exist() {
    let mailbox = mailbox();
    let error = mailbox
        .store
        .upsert_messages(9999, &[message("m1", "x", DECEMBER)])
        .unwrap_err();
    assert!(matches!(error, StoreError::UnknownFolder(9999)), "{error}");
}

#[test]
fn a_conversation_gathers_its_messages_across_folders_oldest_first() {
    let mailbox = mailbox();
    let mut question = message("m1", "Question", DECEMBER);
    let mut answer = message("m2", "RE: Question", DECEMBER + 5000);
    let mut other = message("m3", "Other", DECEMBER + 1000);
    question.conversation_id = Some("c1".into());
    answer.conversation_id = Some("c1".into());
    other.conversation_id = Some("c2".into());
    mailbox
        .store
        .upsert_messages(mailbox.inbox, &[answer, other])
        .unwrap();
    mailbox
        .store
        .upsert_messages(mailbox.archive, &[question])
        .unwrap();
    let thread: Vec<String> = mailbox
        .store
        .conversation(mailbox.account, "c1")
        .unwrap()
        .into_iter()
        .map(|message| message.remote_id)
        .collect();
    assert_eq!(thread, ["m1", "m2"]);
}

fn counts(mailbox: &Mailbox, folder_id: i64) -> (i64, i64) {
    let folder = mailbox.store.folder(folder_id).unwrap().unwrap();
    (folder.total_count, folder.unread_count)
}

#[test]
fn local_actions_keep_the_folder_counters_in_step() {
    let mailbox = mailbox();
    mailbox
        .store
        .upsert_messages(
            mailbox.inbox,
            &[
                message("m1", "One", DECEMBER),
                message("m2", "Two", DECEMBER + 1),
                message("m3", "Three", DECEMBER + 2),
            ],
        )
        .unwrap();
    mailbox
        .store
        .set_folder_counts(mailbox.inbox, 3, 3)
        .unwrap();
    let ids: Vec<i64> = mailbox
        .store
        .messages_in_folder(mailbox.inbox, 10, 0)
        .unwrap()
        .iter()
        .map(|message| message.id)
        .collect();

    // Reading twice only counts once.
    assert_eq!(mailbox.store.set_read(&ids[..2], true).unwrap(), 2);
    assert_eq!(mailbox.store.set_read(&ids[..2], true).unwrap(), 0);
    assert_eq!(counts(&mailbox, mailbox.inbox), (3, 1));
    assert_eq!(mailbox.store.set_read(&ids[..1], false).unwrap(), 1);
    assert_eq!(counts(&mailbox, mailbox.inbox), (3, 2));

    // ids[0] is unread, ids[1] is read: archive both.
    assert_eq!(
        mailbox
            .store
            .move_messages(&ids[..2], mailbox.archive)
            .unwrap(),
        2
    );
    assert_eq!(
        mailbox
            .store
            .move_messages(&ids[..2], mailbox.archive)
            .unwrap(),
        0
    );
    assert_eq!(counts(&mailbox, mailbox.inbox), (1, 1));
    assert_eq!(counts(&mailbox, mailbox.archive), (2, 1));

    assert_eq!(mailbox.store.delete_messages(&ids).unwrap(), 3);
    assert_eq!(counts(&mailbox, mailbox.inbox), (0, 0));
    assert_eq!(counts(&mailbox, mailbox.archive), (0, 0));
    assert_eq!(mailbox.store.delete_messages(&ids).unwrap(), 0);
    assert_eq!(
        counts(&mailbox, mailbox.inbox),
        (0, 0),
        "counters never go below zero"
    );
    assert_eq!(mailbox.store.set_read(&[], true).unwrap(), 0);
}

#[test]
fn flags_toggle_and_report_what_changed() {
    let mailbox = mailbox();
    mailbox
        .store
        .upsert_messages(
            mailbox.inbox,
            &[
                message("m1", "One", DECEMBER),
                message("m2", "Two", DECEMBER),
            ],
        )
        .unwrap();
    let ids: Vec<i64> = mailbox
        .store
        .messages_in_folder(mailbox.inbox, 10, 0)
        .unwrap()
        .iter()
        .map(|message| message.id)
        .collect();
    assert_eq!(mailbox.store.set_flagged(&ids, true).unwrap(), 2);
    assert_eq!(mailbox.store.set_flagged(&ids, true).unwrap(), 0);
    assert_eq!(mailbox.store.set_flagged(&ids[..1], false).unwrap(), 1);
    assert_eq!(search(&mailbox, "is:flagged").len(), 1);
    assert_eq!(mailbox.store.set_flagged(&[], true).unwrap(), 0);
}

#[test]
fn the_sync_can_compare_and_forget_what_the_server_dropped() {
    let mailbox = mailbox();
    let mut first = message("m1", "Budget one", DECEMBER);
    first.change_key = Some("ck1".into());
    mailbox
        .store
        .upsert_messages(
            mailbox.inbox,
            &[first, message("m2", "Budget two", DECEMBER)],
        )
        .unwrap();
    let mut keys = mailbox.store.remote_keys(mailbox.inbox).unwrap();
    keys.sort();
    assert_eq!(
        keys,
        [
            ("m1".to_owned(), Some("ck1".to_owned())),
            ("m2".to_owned(), None)
        ]
    );

    assert_eq!(
        mailbox
            .store
            .remote_ids_since(mailbox.inbox, None)
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        mailbox
            .store
            .remote_ids_since(mailbox.inbox, Some(DECEMBER + 1))
            .unwrap()
            .len(),
        0
    );
    let first_id = mailbox
        .store
        .message_by_remote_id(mailbox.account, "m1")
        .unwrap()
        .unwrap()
        .id;
    mailbox.store.set_remote_id(first_id, "m1-moved").unwrap();
    assert_eq!(
        mailbox.store.message(first_id).unwrap().unwrap().remote_id,
        "m1-moved"
    );
    mailbox.store.set_remote_id(first_id, "m1").unwrap();

    let forgotten = mailbox
        .store
        .forget_remote_ids(mailbox.account, &["m2".to_owned(), "never-seen".to_owned()])
        .unwrap();
    assert_eq!(forgotten, 1);
    assert_eq!(search(&mailbox, "budget"), ["m1"]);
}

#[test]
fn attachments_follow_the_server_and_keep_downloaded_files() {
    let mailbox = mailbox();
    mailbox
        .store
        .upsert_messages(mailbox.inbox, &[message("m1", "Files", DECEMBER)])
        .unwrap();
    let id = mailbox
        .store
        .messages_in_folder(mailbox.inbox, 1, 0)
        .unwrap()[0]
        .id;
    let report = NewAttachment {
        remote_id: "a1".into(),
        name: "report.pdf".into(),
        mime_type: "application/pdf".into(),
        size: 2048,
        ..NewAttachment::default()
    };
    let logo = NewAttachment {
        remote_id: "a2".into(),
        name: "logo.png".into(),
        mime_type: "image/png".into(),
        size: 512,
        is_inline: true,
        content_id: Some("logo@example".into()),
    };
    mailbox
        .store
        .replace_attachments(id, &[report.clone(), logo])
        .unwrap();
    let cached = mailbox.store.attachments(id).unwrap();
    assert_eq!(cached.len(), 2);
    assert!(cached[1].is_inline);
    assert_eq!(cached[1].content_id.as_deref(), Some("logo@example"));
    mailbox
        .store
        .set_attachment_path(cached[0].id, Some("/cache/report.pdf"))
        .unwrap();

    let mut renamed = report;
    renamed.name = "report-final.pdf".into();
    mailbox.store.replace_attachments(id, &[renamed]).unwrap();
    let cached = mailbox.store.attachments(id).unwrap();
    assert_eq!(cached.len(), 1);
    assert_eq!(cached[0].name, "report-final.pdf");
    assert_eq!(cached[0].local_path.as_deref(), Some("/cache/report.pdf"));

    mailbox.store.delete_messages(&[id]).unwrap();
    assert!(mailbox.store.attachments(id).unwrap().is_empty());
}

// ---------------------------------------------------------------------------------------
// Search
// ---------------------------------------------------------------------------------------

fn searchable() -> Mailbox {
    let mailbox = mailbox();
    let mut budget = message("budget", "Budget prévisionnel 2027", DECEMBER + 3 * DAY);
    budget.has_attachments = true;
    let mut meeting = message("meeting", "Réunion décalée à mardi", DECEMBER + 2 * DAY);
    meeting.sender = Recipient::new("Grace Hopper", "grace@example.com");
    meeting.to = vec![Recipient::new("Ada Lovelace", "ada@example.com")];
    meeting.is_read = true;
    let mut old = message("old", "Old budget notes", DECEMBER - 40 * DAY);
    old.is_read = true;
    old.is_flagged = true;
    mailbox
        .store
        .upsert_messages(mailbox.inbox, &[budget, meeting])
        .unwrap();
    mailbox
        .store
        .upsert_messages(mailbox.archive, &[old])
        .unwrap();
    let id = mailbox
        .store
        .message_by_remote_id(mailbox.account, "meeting")
        .unwrap()
        .unwrap()
        .id;
    mailbox
        .store
        .set_body(
            id,
            "<p>La salle Turing est réservée, apportez le café.</p>",
            "La salle Turing est réservée, apportez le café.",
        )
        .unwrap();
    mailbox
}

#[test]
fn words_match_by_prefix_without_accents_or_case_newest_first() {
    let mailbox = searchable();
    assert_eq!(search(&mailbox, "budget"), ["budget", "old"]);
    assert_eq!(search(&mailbox, "BUDG"), ["budget", "old"]);
    assert_eq!(search(&mailbox, "reunion decalee"), ["meeting"]);
    assert_eq!(search(&mailbox, "previsionnel"), ["budget"]);
    assert_eq!(search(&mailbox, "budget notes"), ["old"]);
    assert!(
        search(&mailbox, "budget réunion").is_empty(),
        "all words must match"
    );
    assert!(search(&mailbox, "").is_empty());
}

#[test]
fn the_body_is_searched_once_it_is_cached() {
    let mailbox = searchable();
    assert_eq!(search(&mailbox, "turing café"), ["meeting"]);
    assert_eq!(search(&mailbox, "\"salle turing\""), ["meeting"]);
    assert!(
        search(&mailbox, "\"turing salle\"").is_empty(),
        "a phrase keeps its order"
    );
    // Without a body, the preview is what the search knows.
    assert_eq!(search(&mailbox, "preview budget prévisionnel"), ["budget"]);
}

#[test]
fn field_operators_limit_where_a_word_matches() {
    let mailbox = searchable();
    assert_eq!(search(&mailbox, "from:grace"), ["meeting"]);
    assert_eq!(search(&mailbox, "from:ada"), ["budget", "old"]);
    assert_eq!(search(&mailbox, "to:ada"), ["meeting"]);
    assert_eq!(search(&mailbox, "to:grace@example.com"), ["budget", "old"]);
    assert_eq!(search(&mailbox, "subject:budget"), ["budget", "old"]);
    assert!(search(&mailbox, "subject:turing").is_empty());
    assert_eq!(search(&mailbox, "from:ada subject:notes"), ["old"]);
}

#[test]
fn flag_and_date_operators_filter_with_or_without_words() {
    let mailbox = searchable();
    assert_eq!(search(&mailbox, "has:attachment"), ["budget"]);
    assert_eq!(search(&mailbox, "is:unread"), ["budget"]);
    assert_eq!(search(&mailbox, "is:read"), ["meeting", "old"]);
    assert_eq!(search(&mailbox, "is:flagged budget"), ["old"]);
    assert_eq!(search(&mailbox, "budget before:2026-12-01"), ["old"]);
    assert_eq!(search(&mailbox, "after:01/12/2026"), ["budget", "meeting"]);
    assert_eq!(
        search(&mailbox, "after:2026-12-03 before:2026-12-04"),
        ["meeting"]
    );
    assert!(search(&mailbox, "budget is:unread before:2026-12-01").is_empty());
}

#[test]
fn a_search_can_stay_in_one_folder_and_in_one_account() {
    let mailbox = searchable();
    let query = SearchQuery::parse("budget", 0);
    let in_archive = mailbox
        .store
        .search(mailbox.account, Some(mailbox.archive), &query, 50)
        .unwrap();
    assert_eq!(in_archive.len(), 1);
    assert_eq!(in_archive[0].message.remote_id, "old");

    let other = mailbox
        .store
        .upsert_account("other@example.com", "Other")
        .unwrap()
        .id;
    assert!(
        mailbox
            .store
            .search(other, None, &query, 50)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        mailbox
            .store
            .search(mailbox.account, None, &query, 1)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn hits_mark_the_matches_in_subject_and_snippet() {
    let mailbox = searchable();
    let hits = mailbox
        .store
        .search(
            mailbox.account,
            None,
            &SearchQuery::parse("réunion turing", 0),
            10,
        )
        .unwrap();
    assert_eq!(hits.len(), 1);
    let marked = |text: &str| format!("{HIGHLIGHT_START}{text}{HIGHLIGHT_END}");
    assert!(
        hits[0].subject.starts_with(&marked("Réunion")),
        "{:?}",
        hits[0].subject
    );
    assert!(
        hits[0].snippet.contains(&marked("Turing")),
        "{:?}",
        hits[0].snippet
    );

    let filtered = mailbox
        .store
        .search(
            mailbox.account,
            None,
            &SearchQuery::parse("is:unread", 0),
            10,
        )
        .unwrap();
    assert_eq!(filtered[0].subject, "Budget prévisionnel 2027");
    assert_eq!(filtered[0].snippet, "");
}

#[test]
fn odd_input_never_breaks_the_search() {
    let mailbox = searchable();
    for text in [
        "\"",
        "budget\"",
        "a AND OR NOT",
        "NEAR(",
        "*",
        "sub ject:",
        "from:\"",
        "(budget",
        "bud-get",
        "c++",
        "^budget",
        "{x}",
    ] {
        let query = SearchQuery::parse(text, 0);
        mailbox
            .store
            .search(mailbox.account, None, &query, 10)
            .unwrap_or_else(|error| panic!("{text:?} failed: {error}"));
    }
}

#[test]
fn purged_bodies_leave_the_headers_searchable() {
    let mailbox = searchable();
    let meeting = mailbox
        .store
        .message_by_remote_id(mailbox.account, "meeting")
        .unwrap()
        .unwrap();
    assert_eq!(
        mailbox.store.purge_bodies_before(DECEMBER).unwrap(),
        0,
        "nothing that old has a body"
    );
    assert_eq!(
        mailbox
            .store
            .purge_bodies_before(DECEMBER + 10 * DAY)
            .unwrap(),
        1
    );
    assert_eq!(mailbox.store.body(meeting.id).unwrap(), None);
    assert!(!mailbox.store.message(meeting.id).unwrap().unwrap().has_body);
    assert!(search(&mailbox, "turing").is_empty());
    assert_eq!(search(&mailbox, "réunion"), ["meeting"]);
}

// ---------------------------------------------------------------------------------------
// Outbox
// ---------------------------------------------------------------------------------------

#[test]
fn actions_replay_in_order_and_a_waiting_one_blocks_the_next() {
    let mailbox = mailbox();
    let first = mailbox
        .store
        .enqueue_outbox(mailbox.account, "mark_read", "{\"id\":1}")
        .unwrap();
    let second = mailbox
        .store
        .enqueue_outbox(mailbox.account, "move", "{\"id\":1}")
        .unwrap();
    assert_eq!(
        mailbox.store.pending_outbox_count(mailbox.account).unwrap(),
        2
    );

    let next = mailbox
        .store
        .next_outbox(mailbox.account, 1000)
        .unwrap()
        .unwrap();
    assert_eq!(
        (next.id, next.kind.as_str(), next.state),
        (first, "mark_read", OutboxState::Pending)
    );
    mailbox.store.mark_outbox_in_flight(first).unwrap();
    assert_eq!(
        mailbox
            .store
            .next_outbox(mailbox.account, 1000)
            .unwrap()
            .unwrap()
            .id,
        second,
        "an action in flight does not hide the next pending one"
    );

    // Offline: the first action waits, and the second must not overtake it.
    mailbox
        .store
        .retry_outbox_later(first, "offline", 5000)
        .unwrap();
    assert_eq!(
        mailbox.store.next_outbox(mailbox.account, 1000).unwrap(),
        None
    );
    let retried = mailbox
        .store
        .next_outbox(mailbox.account, 5000)
        .unwrap()
        .unwrap();
    assert_eq!(retried.id, first);
    assert_eq!(retried.attempts, 1);
    assert_eq!(retried.last_error.as_deref(), Some("offline"));

    mailbox.store.remove_outbox(first).unwrap();
    assert_eq!(
        mailbox
            .store
            .next_outbox(mailbox.account, 5000)
            .unwrap()
            .unwrap()
            .id,
        second
    );
}

#[test]
fn a_refused_action_stays_visible_but_no_longer_counts_as_pending() {
    let mailbox = mailbox();
    let refused = mailbox
        .store
        .enqueue_outbox(mailbox.account, "send", "{}")
        .unwrap();
    let later = mailbox
        .store
        .enqueue_outbox(mailbox.account, "mark_read", "{}")
        .unwrap();
    mailbox
        .store
        .fail_outbox(refused, "recipient refused")
        .unwrap();
    assert_eq!(
        mailbox.store.pending_outbox_count(mailbox.account).unwrap(),
        1
    );
    assert_eq!(
        mailbox
            .store
            .next_outbox(mailbox.account, 0)
            .unwrap()
            .unwrap()
            .id,
        later
    );
    let all = mailbox.store.outbox(mailbox.account).unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].state, OutboxState::Failed);
    assert_eq!(all[0].last_error.as_deref(), Some("recipient refused"));
}

#[test]
fn nothing_stays_in_flight_across_a_restart() {
    let mailbox = mailbox();
    let id = mailbox
        .store
        .enqueue_outbox(mailbox.account, "delete", "{}")
        .unwrap();
    mailbox.store.mark_outbox_in_flight(id).unwrap();
    assert_eq!(mailbox.store.next_outbox(mailbox.account, 0).unwrap(), None);
    assert_eq!(
        mailbox
            .store
            .reset_outbox_in_flight(mailbox.account)
            .unwrap(),
        1
    );
    assert_eq!(
        mailbox
            .store
            .next_outbox(mailbox.account, 0)
            .unwrap()
            .unwrap()
            .id,
        id
    );
}

#[test]
fn the_cache_on_disk_survives_a_reopen_with_its_search_index() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("cache.sqlite3");
    let account = {
        let store = Store::open(&path).unwrap();
        let account = store.upsert_account("me@example.com", "Me").unwrap().id;
        let folders = store
            .replace_folders(account, &[folder("f-inbox", "Inbox", FolderKind::Inbox)])
            .unwrap();
        store
            .upsert_messages(
                folders[0].id,
                &[message("m1", "Persistent budget", DECEMBER)],
            )
            .unwrap();
        store.enqueue_outbox(account, "mark_read", "{}").unwrap();
        account
    };
    let store = Store::open(&path).unwrap();
    let hits = store
        .search(account, None, &SearchQuery::parse("persistent", 0), 10)
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(store.pending_outbox_count(account).unwrap(), 1);
}

// ---------------------------------------------------------------------------------------
// People
// ---------------------------------------------------------------------------------------

fn people(mailbox: &Mailbox, text: &str) -> Vec<String> {
    mailbox
        .store
        .people(mailbox.account, text, 10)
        .unwrap()
        .into_iter()
        .map(|person| person.address)
        .collect()
}

#[test]
fn people_come_from_senders_and_recipients_the_most_written_to_first() {
    let mailbox = mailbox();
    let sent = mailbox
        .store
        .folder_by_kind(mailbox.account, FolderKind::Sent)
        .unwrap()
        .unwrap()
        .id;
    // Ada wrote three times; the owner wrote twice to Alan, with Hélène in copy once.
    let received: Vec<NewMessage> = (0..3)
        .map(|index| message(&format!("in-{index}"), "News", DECEMBER + index * DAY))
        .collect();
    mailbox
        .store
        .upsert_messages(mailbox.inbox, &received)
        .unwrap();
    let outgoing: Vec<NewMessage> = (0..2)
        .map(|index| {
            let mut sent = message(&format!("out-{index}"), "Plan", DECEMBER + index * DAY);
            sent.sender = Recipient::new("Me", "me@example.com");
            sent.to = vec![Recipient::new("Alan Turing", "Alan.Turing@example.com")];
            if index == 0 {
                sent.cc = vec![Recipient::new("Hélène Dupont", "helene@example.org")];
            }
            sent
        })
        .collect();
    mailbox.store.upsert_messages(sent, &outgoing).unwrap();

    assert_eq!(
        people(&mailbox, ""),
        [
            "alan.turing@example.com",
            "ada@example.com",
            "grace@example.com",
            "helene@example.org",
            "me@example.com",
        ],
        "written to twice beats heard from three times; addresses compare without case"
    );
    assert_eq!(people(&mailbox, "al"), ["alan.turing@example.com"]);
    assert_eq!(people(&mailbox, "TUR"), ["alan.turing@example.com"]);
    assert_eq!(people(&mailbox, "helene dup"), ["helene@example.org"]);
    assert_eq!(people(&mailbox, "example.org"), ["helene@example.org"]);
    assert!(people(&mailbox, "nobody").is_empty());
    assert_eq!(
        mailbox.store.people(mailbox.account, "", 2).unwrap().len(),
        2
    );

    let alan = &mailbox.store.people(mailbox.account, "alan", 1).unwrap()[0];
    assert_eq!(alan.name, "Alan Turing");
}

#[test]
fn people_without_address_are_left_out() {
    let mailbox = mailbox();
    // The message list of Outlook Web only has the names of the recipients.
    let mut listed = message("m1", "Team update", DECEMBER);
    listed.to = vec![Recipient::new("Grace Hopper", "")];
    mailbox
        .store
        .upsert_messages(mailbox.inbox, &[listed])
        .unwrap();
    assert_eq!(people(&mailbox, ""), ["ada@example.com"]);
}

#[test]
fn a_photo_and_the_lack_of_one_are_remembered_by_address() {
    let mailbox = mailbox();
    let store = &mailbox.store;
    assert_eq!(
        store.photo(mailbox.account, "ada@example.com").unwrap(),
        None
    );
    store
        .set_photo(mailbox.account, "Ada@Example.com ", Some(&[1, 2, 3]), 100)
        .unwrap();
    store
        .set_photo(mailbox.account, "alan@example.com", None, 100)
        .unwrap();
    let ada = store
        .photo(mailbox.account, "ada@example.com")
        .unwrap()
        .unwrap();
    assert_eq!((ada.data, ada.fetched_at), (Some(vec![1, 2, 3]), 100));
    let alan = store
        .photo(mailbox.account, "ALAN@example.com")
        .unwrap()
        .unwrap();
    assert_eq!(alan.data, None, "known to have none");
    store
        .set_photo(mailbox.account, "alan@example.com", Some(&[9]), 200)
        .unwrap();
    let alan = store
        .photo(mailbox.account, "alan@example.com")
        .unwrap()
        .unwrap();
    assert_eq!((alan.data, alan.fetched_at), (Some(vec![9]), 200));
}

#[test]
fn what_a_message_is_about_is_learned_and_kept_when_a_list_does_not_say() {
    let mailbox = mailbox();
    let line = |kind| NewMessage {
        remote_id: "m1".into(),
        subject: "Release plan review".into(),
        kind,
        ..NewMessage::default()
    };
    let put = |kind| {
        let messages = [line(kind)];
        mailbox
            .store
            .upsert_messages(mailbox.inbox, &messages)
            .unwrap();
        mailbox
            .store
            .message_by_remote_id(mailbox.account, "m1")
            .unwrap()
            .unwrap()
    };
    let message = put(None);
    assert_eq!(message.kind, None, "not known yet");
    mailbox
        .store
        .set_kind(message.id, MessageKind::Invitation)
        .unwrap();
    assert_eq!(put(None).kind, Some(MessageKind::Invitation));
    assert_eq!(
        put(Some(MessageKind::Cancellation)).kind,
        Some(MessageKind::Cancellation)
    );
}

#[test]
fn the_meeting_of_a_message_round_trips() {
    let mailbox = mailbox();
    mailbox
        .store
        .upsert_messages(
            mailbox.inbox,
            &[NewMessage {
                remote_id: "m1".into(),
                ..NewMessage::default()
            }],
        )
        .unwrap();
    let id = mailbox
        .store
        .message_by_remote_id(mailbox.account, "m1")
        .unwrap()
        .unwrap()
        .id;
    assert_eq!(mailbox.store.meeting(id).unwrap(), None);
    let meeting = Meeting {
        start: Some(DECEMBER),
        end: Some(DECEMBER + DAY),
        location: "Salle Turing".into(),
        organizer: Recipient::new("Grace", "grace@example.com"),
        standing: Standing::Tentative,
        conflicts: vec!["Point hebdomadaire".into()],
        conflict_count: 2,
        proposed: Some((1, 2)),
        can_answer: true,
        ..Meeting::default()
    };
    mailbox.store.set_meeting(id, &meeting).unwrap();
    assert_eq!(mailbox.store.meeting(id).unwrap(), Some(meeting));
}
