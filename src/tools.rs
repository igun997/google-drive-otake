//! What the workspace's agent and MCP clients can do in Google Drive.

use otake_plugin_sdk::connector::Entry;
use otake_plugin_sdk::host::http::encode;
use otake_plugin_sdk::tools::Tools;
use otake_plugin_sdk::{json, Error, Result, Tool, Value};

use crate::connector::{kept, links};
use crate::drive::{self, API};
use crate::Drive;

pub fn declared() -> Vec<Tool> {
    vec![
        Tool {
            name: "search".to_owned(),
            description: "Search the whole Google Drive of the account that is signed in, by the words files contain or are named with. Answers names, kinds, times of the last change and links.".to_owned(),
            schema: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["query"],
                "properties": {
                    "query": {"type": "string", "minLength": 1, "description": "Words to look for."},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 50, "default": 10},
                },
            }),
            changes: false,
        },
        Tool {
            name: "link".to_owned(),
            description: "The address at which a synced file opens in Google Drive, and who it is shared with.".to_owned(),
            schema: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["path"],
                "properties": {
                    "path": {"type": "string", "description": "The workspace path of a file in a folder linked to Google Drive."},
                },
            }),
            changes: false,
        },
        Tool {
            name: "share".to_owned(),
            description: "Share a synced file with a person in Google Drive. Google mails them the invitation.".to_owned(),
            schema: json!({
                "type": "object",
                "additionalProperties": false,
                "required": ["path", "email"],
                "properties": {
                    "path": {"type": "string", "description": "The workspace path of a file in a folder linked to Google Drive."},
                    "email": {"type": "string", "description": "The address of the person."},
                    "role": {"type": "string", "enum": ["reader", "commenter", "writer"], "default": "reader"},
                },
            }),
            changes: true,
        },
    ]
}

/// The file of Drive behind a path of the workspace.
pub fn locate(path: &str) -> Result<Entry> {
    for link in links()? {
        let inside = if link.folder.is_empty() {
            Some(path)
        } else {
            path.strip_prefix(&link.folder)
                .and_then(|rest| rest.strip_prefix('/'))
        };
        let Some(inside) = inside else { continue };
        let found = kept(&link.id)?
            .unwrap_or_default()
            .into_iter()
            .find(|entry| entry.path == inside);
        if let Some(entry) = found {
            return Ok(entry);
        }
    }
    Err(Error::not_found(format!(
        "{path} is not in a folder linked to Google Drive, or has not been synced yet"
    )))
}

fn text<'a>(args: &'a Value, name: &str) -> Result<&'a str> {
    args[name]
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| Error::invalid(format!("`{name}` is required")))
}

fn role(args: &Value) -> Result<&str> {
    match args["role"].as_str().unwrap_or("reader") {
        role @ ("reader" | "commenter" | "writer") => Ok(role),
        other => Err(Error::invalid(format!(
            "`{other}` is not a role: reader, commenter or writer"
        ))),
    }
}

fn may(role: &str) -> &'static str {
    match role {
        "writer" | "owner" | "organizer" | "fileOrganizer" => "can edit",
        "commenter" => "can comment",
        _ => "can view",
    }
}

/// A file's kind in a word.
fn kind(mime_type: &str) -> &str {
    match mime_type {
        drive::FOLDER => "folder",
        "application/vnd.google-apps.document" => "Google Doc",
        "application/vnd.google-apps.spreadsheet" => "Google Sheet",
        "application/vnd.google-apps.presentation" => "Google Slides",
        "application/pdf" => "PDF",
        other => other.rsplit('/').next().unwrap_or(other),
    }
}

fn search(args: &Value) -> Result<String> {
    let query = text(args, "query")?;
    let limit = args["limit"].as_u64().unwrap_or(10).clamp(1, 50);
    let found = drive::get(&format!(
        "/files?q={}&fields={}&pageSize={limit}&supportsAllDrives=true&includeItemsFromAllDrives=true",
        encode(&format!(
            "(fullText contains {q} or name contains {q}) and trashed = false",
            q = drive::quoted(query)
        )),
        encode("files(id,name,mimeType,modifiedTime,webViewLink)"),
    ))?;
    let lines: Vec<String> = found["files"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|file| {
            format!(
                "- {} ({}, changed {}): {}",
                file["name"].as_str().unwrap_or_default(),
                kind(file["mimeType"].as_str().unwrap_or_default()),
                file["modifiedTime"]
                    .as_str()
                    .unwrap_or_default()
                    .get(..10)
                    .unwrap_or_default(),
                file["webViewLink"].as_str().unwrap_or("no link"),
            )
        })
        .collect();
    if lines.is_empty() {
        return Ok(format!("Nothing in Google Drive matches \"{query}\"."));
    }
    Ok(lines.join("\n"))
}

/// The link of a file and the people it is shared with, as lines.
pub fn sharing(entry: &Entry) -> Result<(String, Vec<(String, String)>)> {
    let file = drive::get(&format!(
        "/files/{}?fields={}&supportsAllDrives=true",
        encode(&entry.id),
        encode("webViewLink,permissions(displayName,emailAddress,role,type)"),
    ))?;
    let people = file["permissions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|permission| {
            let who = match permission["type"].as_str() {
                Some("anyone") => "Anyone with the link".to_owned(),
                Some("domain") => "Everyone in the organisation".to_owned(),
                _ => permission["emailAddress"]
                    .as_str()
                    .or_else(|| permission["displayName"].as_str())
                    .unwrap_or("Someone")
                    .to_owned(),
            };
            let access = match permission["role"].as_str() {
                Some("owner") => "owner",
                other => may(other.unwrap_or_default()),
            };
            (who, access.to_owned())
        })
        .collect();
    Ok((
        file["webViewLink"].as_str().unwrap_or_default().to_owned(),
        people,
    ))
}

impl Tools for Drive {
    fn call(&mut self, name: &str, args: &Value) -> Result<String> {
        match name {
            "search" => search(args),
            "link" => {
                let path = text(args, "path")?;
                let (link, people) = sharing(&locate(path)?)?;
                let mut lines = vec![format!("{path} opens at {link}")];
                lines.extend(
                    people
                        .into_iter()
                        .map(|(who, access)| format!("- {who}: {access}")),
                );
                Ok(lines.join("\n"))
            }
            "share" => {
                let (path, email, role) = (text(args, "path")?, text(args, "email")?, role(args)?);
                let entry = locate(path)?;
                drive::send(
                    "POST",
                    format!(
                        "{API}/files/{}/permissions?supportsAllDrives=true&sendNotificationEmail=true&fields=id",
                        encode(&entry.id)
                    ),
                    &json!({"type": "user", "role": role, "emailAddress": email}),
                )?;
                Ok(format!("{email} {} {path} now.", may(role)))
            }
            other => Err(Error::not_found(format!(
                "Google Drive has no tool `{other}`"
            ))),
        }
    }

    fn preview(&mut self, name: &str, args: &Value) -> Result<String> {
        Ok(match name {
            "share" => format!(
                "Share {} with {} ({})",
                text(args, "path")?,
                text(args, "email")?,
                may(role(args)?)
            ),
            other => other.replace('_', " "),
        })
    }
}
