//! Always on a home folder made for the test: never on the settings of this computer.

use std::fs;
use std::path::Path;

use percent_encoding::percent_decode_str;
use serde_json::Value;

use super::*;

const CLAUDE: &str = include_str!("../../tests/fixtures/install/claude_with_keys.json");
const CODEX: &str = include_str!("../../tests/fixtures/install/codex_with_comments.toml");

fn machine(home: &Path) -> Machine {
    Machine {
        home: home.to_path_buf(),
        programs: Vec::new(),
    }
}

/// A home where the program has these settings.
fn seeded(client: Client, contents: &str) -> (tempfile::TempDir, Machine, PathBuf) {
    let home = tempfile::tempdir().unwrap();
    let path = client.file(home.path());
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, contents).unwrap();
    let machine = machine(home.path());
    (home, machine, path)
}

fn endpoint(token: &str) -> Endpoint {
    Endpoint::new(40725, token)
}

#[test]
fn a_program_is_set_up_then_outdated_by_another_token_then_cleared() {
    for client in [
        Client::ClaudeCode,
        Client::Codex,
        Client::CopilotCli,
        Client::Cursor,
    ] {
        let home = tempfile::tempdir().unwrap();
        let machine = machine(home.path());
        assert_eq!(client.setup(&endpoint("one"), &machine), Setup::NoProgram);
        assert!(matches!(
            client.install(&endpoint("one"), &machine),
            Err(InstallError::NoProgram(_))
        ));
        let file = client.file(home.path());
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::create_dir_all(home.path().join(".claude")).unwrap();
        assert_eq!(client.setup(&endpoint("one"), &machine), Setup::Missing);
        client.install(&endpoint("one"), &machine).unwrap();
        assert_eq!(client.setup(&endpoint("one"), &machine), Setup::Done);
        assert_eq!(client.setup(&endpoint("two"), &machine), Setup::Outdated);
        client.install(&endpoint("two"), &machine).unwrap();
        assert_eq!(client.setup(&endpoint("two"), &machine), Setup::Done);
        client.remove(&machine).unwrap();
        assert_eq!(client.setup(&endpoint("two"), &machine), Setup::Missing);
    }
}

#[test]
fn the_rest_of_a_json_file_stays_as_it_was() {
    let (_home, machine, path) = seeded(Client::ClaudeCode, CLAUDE);
    Client::ClaudeCode
        .install(&endpoint("one"), &machine)
        .unwrap();
    let text = fs::read_to_string(&path).unwrap();
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["numStartups"], 12);
    assert_eq!(value["mcpServers"]["other"]["command"], "npx");
    assert_eq!(value["mcpServers"]["rustlook"]["type"], "http");
    let place = |key: &str| text.find(key).unwrap();
    assert!(place("numStartups") < place("\"theme\""));
    assert!(place("\"theme\"") < place("mcpServers"));
    assert!(place("mcpServers") < place("projects"));

    Client::ClaudeCode.remove(&machine).unwrap();
    let value: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(value["mcpServers"]["other"]["command"], "npx");
    assert!(value["mcpServers"].get("rustlook").is_none());
}

#[test]
fn the_comments_of_a_toml_file_stay() {
    let (_home, machine, path) = seeded(Client::Codex, CODEX);
    Client::Codex.install(&endpoint("one"), &machine).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("# my codex settings"));
    assert!(text.contains("model = \"gpt-5\"  # default model"));
    assert!(text.contains("[mcp_servers.rustlook]"));
    assert!(text.contains("http_headers = { Authorization = \"Bearer one\" }"));
    Client::Codex.remove(&machine).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("[mcp_servers.other]") && !text.contains("rustlook"));
}

#[test]
fn a_file_that_cannot_be_read_is_left_alone() {
    for (client, broken) in [
        (Client::ClaudeCode, "{ \"mcpServers\": "),
        (Client::ClaudeCode, "{ \"mcpServers\": [] }"),
        (Client::Codex, "model = "),
    ] {
        let (_home, machine, path) = seeded(client, broken);
        assert!(matches!(
            client.install(&endpoint("one"), &machine),
            Err(InstallError::Malformed { .. })
        ));
        assert!(client.remove(&machine).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), broken);
    }
}

#[test]
fn what_was_there_first_is_kept_once() {
    let (_home, machine, path) = seeded(Client::ClaudeCode, CLAUDE);
    for token in ["one", "two"] {
        Client::ClaudeCode
            .install(&endpoint(token), &machine)
            .unwrap();
    }
    let backup = path.with_file_name(".claude.json.bak-rustlook");
    assert_eq!(fs::read_to_string(backup).unwrap(), CLAUDE);
}

#[cfg(unix)]
#[test]
fn a_file_with_the_token_is_for_the_user_alone() {
    use std::os::unix::fs::PermissionsExt as _;
    let (_home, machine, path) = seeded(Client::ClaudeCode, CLAUDE);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    Client::ClaudeCode
        .install(&endpoint("one"), &machine)
        .unwrap();
    let mode = fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[cfg(unix)]
#[test]
fn settings_that_are_a_link_stay_one() {
    let (home, machine, path) = seeded(Client::ClaudeCode, CLAUDE);
    let kept = home.path().join("dotfiles.json");
    fs::rename(&path, &kept).unwrap();
    std::os::unix::fs::symlink(&kept, &path).unwrap();
    Client::ClaudeCode
        .install(&endpoint("one"), &machine)
        .unwrap();
    assert!(fs::symlink_metadata(&path).unwrap().is_symlink());
    assert!(fs::read_to_string(&kept).unwrap().contains("Bearer one"));
}

#[test]
fn vs_code_is_asked_through_its_own_address() {
    let (_home, machine, _) = seeded(Client::VsCode, "{}");
    let Installed::OpenUrl(url) = Client::VsCode
        .install(&endpoint("tok en&1"), &machine)
        .unwrap()
    else {
        panic!("VS Code asks the user itself");
    };
    let encoded = url.strip_prefix("vscode:mcp/install?").unwrap();
    assert!(!encoded.contains(['{', '"', ' ', '&']));
    let decoded = percent_decode_str(encoded).decode_utf8().unwrap();
    let value: Value = serde_json::from_str(&decoded).unwrap();
    assert_eq!(value["name"], "rustlook");
    assert_eq!(value["headers"]["Authorization"], "Bearer tok en&1");
}
