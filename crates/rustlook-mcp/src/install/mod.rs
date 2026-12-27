//! Puts the MCP server in the settings of the agents of this computer, and takes it out.
//! Everything else in those files stays as it was, comments and order included.
//!
//! Adapted from rusty-teams (MIT, see `LICENSE-rusty-teams`).

mod json_file;
mod toml_file;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::{Value, json};

use crate::{Endpoint, Machine, files};

/// The name of the server in the settings of an agent.
const SERVER_NAME: &str = "rustlook";
/// What a file held before Rustlook first changed it is kept under this suffix.
const BACKUP: &str = ".bak-rustlook";

/// A program that can use the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Client {
    ClaudeCode,
    Codex,
    CopilotCli,
    VsCode,
    Cursor,
}

/// Where a program stands with the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setup {
    /// The program is not on this computer.
    NoProgram,
    Missing,
    /// It has the server, at another port or with another token.
    Outdated,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Installed {
    Written,
    /// The program asks the user itself, once this address is opened.
    OpenUrl(String),
}

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("{} is not on this computer", .0.name())]
    NoProgram(Client),
    #[error("{path}: {source}")]
    File {
        path: PathBuf,
        source: std::io::Error,
    },
    /// Left as it is: Rustlook does not write over what it cannot read.
    #[error("{path} is not valid: {message}")]
    Malformed { path: PathBuf, message: String },
}

impl InstallError {
    fn malformed(path: &Path, message: impl ToString) -> Self {
        InstallError::Malformed {
            path: path.to_path_buf(),
            message: message.to_string(),
        }
    }
}

/// What the settings of a program say of the server.
#[derive(Clone, PartialEq, Eq)]
struct ServerEntry {
    url: String,
    authorization: String,
}

impl ServerEntry {
    fn new(endpoint: &Endpoint) -> Self {
        ServerEntry {
            url: endpoint.url.clone(),
            authorization: format!("Bearer {}", endpoint.token),
        }
    }

    fn from_json(value: &Value) -> Option<Self> {
        Some(ServerEntry {
            url: value.get("url")?.as_str()?.to_owned(),
            authorization: value
                .pointer("/headers/Authorization")?
                .as_str()?
                .to_owned(),
        })
    }

    fn to_json(&self) -> Value {
        json!({
            "type": "http",
            "url": self.url,
            "headers": { "Authorization": self.authorization },
        })
    }
}

impl Client {
    pub const ALL: [Client; 5] = [
        Client::ClaudeCode,
        Client::Codex,
        Client::CopilotCli,
        Client::VsCode,
        Client::Cursor,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Client::ClaudeCode => "Claude Code",
            Client::Codex => "Codex CLI",
            Client::CopilotCli => "Copilot CLI",
            Client::VsCode => "VS Code",
            Client::Cursor => "Cursor",
        }
    }

    /// The file the program keeps its servers in.
    pub fn file(self, home: &Path) -> PathBuf {
        match self {
            Client::ClaudeCode => home.join(".claude.json"),
            Client::Codex => home.join(".codex").join("config.toml"),
            Client::CopilotCli => home.join(".copilot").join("mcp-config.json"),
            Client::Cursor => home.join(".cursor").join("mcp.json"),
            Client::VsCode => {
                let settings = if cfg!(windows) {
                    home.join("AppData").join("Roaming")
                } else if cfg!(target_os = "macos") {
                    home.join("Library").join("Application Support")
                } else {
                    home.join(".config")
                };
                settings.join("Code").join("User").join("mcp.json")
            }
        }
    }

    /// The key the servers are under, in the programs that use JSON.
    fn json_key(self) -> Option<&'static str> {
        match self {
            Client::Codex => None,
            Client::VsCode => Some("servers"),
            _ => Some("mcpServers"),
        }
    }

    fn is_here(self, machine: &Machine) -> bool {
        let file = self.file(&machine.home);
        let folder = match self {
            Client::ClaudeCode => machine.home.join(".claude"),
            _ => file.parent().unwrap_or(&file).to_path_buf(),
        };
        let programs: &[&str] = match self {
            Client::ClaudeCode => &["claude"],
            Client::Codex => &["codex"],
            Client::CopilotCli => &["copilot"],
            Client::VsCode => &["code"],
            Client::Cursor => &["cursor", "cursor-agent"],
        };
        file.exists()
            || folder.exists()
            || programs.iter().any(|name| machine.program(name).is_some())
    }

    fn read(self, path: &Path) -> Result<Option<ServerEntry>, InstallError> {
        match self.json_key() {
            Some(key) => json_file::read_entry(path, key),
            None => toml_file::read_entry(path),
        }
    }

    /// Where the program stands with the server at `endpoint`.
    pub fn setup(self, endpoint: &Endpoint, machine: &Machine) -> Setup {
        match self.read(&self.file(&machine.home)) {
            Ok(Some(entry)) if entry == ServerEntry::new(endpoint) => Setup::Done,
            Ok(Some(_)) => Setup::Outdated,
            _ if self.is_here(machine) => Setup::Missing,
            _ => Setup::NoProgram,
        }
    }

    /// Gives the program the server at `endpoint`, in place of what it had.
    pub fn install(
        self,
        endpoint: &Endpoint,
        machine: &Machine,
    ) -> Result<Installed, InstallError> {
        if !self.is_here(machine) {
            return Err(InstallError::NoProgram(self));
        }
        let entry = ServerEntry::new(endpoint);
        let mut value = entry.to_json();
        if self == Client::VsCode {
            value["name"] = SERVER_NAME.into();
            let encoded = utf8_percent_encode(&value.to_string(), NON_ALPHANUMERIC).to_string();
            return Ok(Installed::OpenUrl(format!("vscode:mcp/install?{encoded}")));
        }
        if self == Client::CopilotCli {
            // It starts with no tool of a server unless told which ones.
            value["tools"] = json!(["*"]);
        }
        let path = self.file(&machine.home);
        match self.json_key() {
            Some(key) => json_file::upsert(&path, key, &value)?,
            None => toml_file::upsert(&path, &entry)?,
        }
        Ok(Installed::Written)
    }

    /// Takes the server out of the settings of the program.
    pub fn remove(self, machine: &Machine) -> Result<(), InstallError> {
        let path = self.file(&machine.home);
        match self.json_key() {
            Some(key) => json_file::remove(&path, key),
            None => toml_file::remove(&path),
        }
    }
}

/// The server as most other programs write it in their settings.
pub fn snippet(endpoint: &Endpoint) -> String {
    let servers = json!({ "mcpServers": { SERVER_NAME: ServerEntry::new(endpoint).to_json() } });
    serde_json::to_string_pretty(&servers).unwrap_or_default()
}

fn read_if_exists(path: &Path) -> Result<Option<String>, InstallError> {
    match std::fs::read_to_string(path) {
        Ok(contents) => Ok(Some(contents)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(InstallError::File {
            path: path.to_path_buf(),
            source,
        }),
    }
}

fn write(path: &Path, contents: &str) -> Result<(), InstallError> {
    files::replace(path, contents, Some(BACKUP)).map_err(|source| InstallError::File {
        path: path.to_path_buf(),
        source,
    })
}
