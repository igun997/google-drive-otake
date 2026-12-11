//! The Google Drive API (v3), as far as this plugin uses it. Every request goes through the
//! host, which adds the sign-in's token and reaches nothing but the hosts the manifest names.

use otake_plugin_sdk::host::http::{encode, Request, Response};
use otake_plugin_sdk::{json, serde_json, Error, Result, Value};
use serde::Deserialize;

pub const API: &str = "https://www.googleapis.com/drive/v3";
pub const UPLOAD: &str = "https://www.googleapis.com/upload/drive/v3";
pub const FOLDER: &str = "application/vnd.google-apps.folder";
pub const SHORTCUT: &str = "application/vnd.google-apps.shortcut";

/// The fields of a file this plugin reads.
pub const FILE_FIELDS: &str =
    "id,name,mimeType,md5Checksum,sha256Checksum,size,modifiedTime,trashed";

/// A file or folder of Drive.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct File {
    pub id: String,
    pub name: String,
    pub mime_type: String,
    pub md5_checksum: Option<String>,
    pub sha256_checksum: Option<String>,
    /// Bytes, which the API writes as text.
    pub size: Option<String>,
    pub modified_time: String,
    pub trashed: bool,
    pub web_view_link: Option<String>,
    /// The folders it is in; read only where a file is moved.
    pub parents: Vec<String>,
}

impl File {
    pub fn is_folder(&self) -> bool {
        self.mime_type == FOLDER
    }

    /// What changes whenever the content does: the checksum of a stored file, the time of
    /// its last change for a document Google keeps in its own form.
    pub fn version(&self) -> String {
        self.md5_checksum
            .clone()
            .unwrap_or_else(|| self.modified_time.clone())
    }

    pub fn bytes(&self) -> u64 {
        self.size
            .as_deref()
            .and_then(|size| size.parse().ok())
            .unwrap_or(0)
    }
}

/// How a document Google keeps in its own form comes out: the extension it gets here and the
/// type it is exported as. `None`: not a document, or one with no file form (a form, a site,
/// a shortcut).
pub fn export_of(mime_type: &str) -> Option<(&'static str, &'static str)> {
    Some(match mime_type {
        "application/vnd.google-apps.document" => (
            "docx",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        ),
        "application/vnd.google-apps.spreadsheet" => (
            "xlsx",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        ),
        "application/vnd.google-apps.presentation" => (
            "pptx",
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        ),
        "application/vnd.google-apps.drawing" => ("pdf", "application/pdf"),
        _ => return None,
    })
}

/// The type a file with this extension is exported as, for a path this plugin made.
pub fn export_type(extension: &str) -> &'static str {
    match extension {
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/pdf",
    }
}

/// A piece of text inside a search of Drive (`name = '...'`).
pub fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// What Google said went wrong, as a failure Otake knows what to do with: one that passes
/// is worth another try, one that names this file alone is not.
pub fn failure(status: u16, body: &[u8]) -> Error {
    let said: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let message = said["error"]["message"]
        .as_str()
        .unwrap_or("no reason given")
        .to_owned();
    let reason = said["error"]["errors"][0]["reason"]
        .as_str()
        .unwrap_or_default();
    match (status, reason) {
        (401, _) => Error::unauthorized("Google no longer accepts the sign-in. Sign in again."),
        (403, "rateLimitExceeded" | "userRateLimitExceeded" | "dailyLimitExceeded") | (429, _) => {
            Error::unavailable("Google is limiting requests for now. The next sync tries again.")
        }
        (403, "exportSizeLimitExceeded") => {
            Error::invalid("this document is too large for Google to export (more than 10 MB)")
        }
        (403, "storageQuotaExceeded") => Error::invalid("the Google Drive is full"),
        (404, _) => Error::not_found(format!("Google Drive has no such file: {message}")),
        (500..=599, _) => Error::unavailable(format!("Google Drive answered {status}: {message}")),
        _ => Error::invalid(format!("Google Drive refused: {message}")),
    }
}

/// Whether Google refused because the file belongs to somebody else.
pub fn not_the_owner(status: u16, body: &[u8]) -> bool {
    let said: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    status == 403 && said["error"]["errors"][0]["reason"] == "insufficientFilePermissions"
}

/// The JSON of an answer, or the failure it says.
pub fn answered(response: &Response) -> Result<Value> {
    if !response.ok() {
        return Err(failure(response.status, &response.body));
    }
    if response.body.is_empty() {
        return Ok(Value::Null);
    }
    response.json()
}

pub fn get(path: &str) -> Result<Value> {
    answered(&Request::get(format!("{API}{path}")).auth().send()?)
}

pub fn send(method: &str, url: String, body: &Value) -> Result<Value> {
    answered(&Request::new(method, url).auth().json(body)?.send()?)
}

/// One file's own fields.
pub fn file(id: &str) -> Result<File> {
    let value = get(&format!(
        "/files/{}?fields={}&supportsAllDrives=true",
        encode(id),
        encode(FILE_FIELDS)
    ))?;
    serde_json::from_value(value).map_err(|e| Error::unavailable(e.to_string()))
}

/// One file's own fields and the folders it is in.
pub fn placed(id: &str) -> Result<File> {
    let value = get(&format!(
        "/files/{}?fields={}&supportsAllDrives=true",
        encode(id),
        encode(&format!("{FILE_FIELDS},parents"))
    ))?;
    serde_json::from_value(value).map_err(|e| Error::unavailable(e.to_string()))
}

/// Everything directly in a folder that is not in the trash, by name.
pub fn children(folder: &str, only_folders: bool) -> Result<Vec<File>> {
    let mut query = format!("{} in parents and trashed = false", quoted(folder));
    if only_folders {
        query.push_str(&format!(" and mimeType = {}", quoted(FOLDER)));
    }
    listed(&query)
}

/// The folders other people shared with the account, by name.
pub fn shared_folders() -> Result<Vec<File>> {
    listed(&format!(
        "sharedWithMe = true and trashed = false and mimeType = {}",
        quoted(FOLDER)
    ))
}

/// Every file a search finds, page after page.
fn listed(query: &str) -> Result<Vec<File>> {
    let mut files = Vec::new();
    let mut page: Option<String> = None;
    loop {
        let mut path = format!(
            "/files?q={}&fields={}&pageSize=1000&orderBy=name,createdTime&supportsAllDrives=true&includeItemsFromAllDrives=true",
            encode(query),
            encode(&format!("nextPageToken,files({FILE_FIELDS})")),
        );
        if let Some(token) = &page {
            path.push_str(&format!("&pageToken={}", encode(token)));
        }
        let mut answer = get(&path)?;
        let listed: Vec<File> = serde_json::from_value(answer["files"].take())
            .map_err(|e| Error::unavailable(format!("Google Drive listed something else: {e}")))?;
        files.extend(listed);
        match answer["nextPageToken"].as_str() {
            Some(next) => page = Some(next.to_owned()),
            None => return Ok(files),
        }
    }
}

/// What an id stands for, as far as choosing a folder needs it: `(id, name, type, in the
/// trash, the id a shortcut points at)`.
pub fn named(id: &str) -> Result<(String, String, String, bool, Option<String>)> {
    let found = get(&format!(
        "/files/{}?fields={}&supportsAllDrives=true",
        encode(id),
        encode("id,name,mimeType,trashed,shortcutDetails(targetId)")
    ))?;
    let text = |key: &str| found[key].as_str().unwrap_or_default().to_owned();
    Ok((
        text("id"),
        text("name"),
        text("mimeType"),
        found["trashed"].as_bool().unwrap_or(false),
        found["shortcutDetails"]["targetId"]
            .as_str()
            .map(str::to_owned),
    ))
}

/// The id of the folder an address names: the address a browser shows for the folder, a
/// sharing link, or the id alone. `None`: nothing of Google Drive, or no folder.
pub fn folder_id_of(address: &str) -> Option<String> {
    let is_id = |text: &str| {
        text.len() >= 10
            && text
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    let address = address.trim();
    if is_id(address) || address == "root" {
        return Some(address.to_owned());
    }
    let rest = address
        .strip_prefix("https://")
        .or_else(|| address.strip_prefix("http://"))
        .unwrap_or(address);
    let rest = rest.strip_prefix("drive.google.com/")?;
    let rest = rest.split('#').next().unwrap_or(rest);
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    // drive/folders/<id>, drive/u/0/folders/<id>, drive/my-drive
    let mut parts = path.split('/');
    while let Some(part) = parts.next() {
        match part {
            "folders" => return parts.next().filter(|id| is_id(id)).map(str::to_owned),
            "my-drive" => return Some("root".to_owned()),
            _ => {}
        }
    }
    // open?id=<id>, folderview?id=<id>
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix("id="))
        .filter(|id| is_id(id))
        .map(str::to_owned)
}

/// The mark from which later changes are counted.
pub fn start_token() -> Result<String> {
    let answer = get("/changes/startPageToken?supportsAllDrives=true")?;
    answer["startPageToken"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| Error::unavailable("Google Drive gave no mark to count changes from"))
}

/// Whether anything in the Drive changed since `token`, and the mark to ask with next time.
/// `None`: the mark is too old to tell.
pub fn changed_since(token: &str) -> Result<Option<(bool, String)>> {
    let response = Request::get(format!(
        "{API}/changes?pageToken={}&pageSize=1&fields={}&supportsAllDrives=true&includeItemsFromAllDrives=true",
        encode(token),
        encode("newStartPageToken,nextPageToken,changes(fileId)"),
    ))
    .auth()
    .send()?;
    if matches!(response.status, 400 | 404 | 410) {
        return Ok(None);
    }
    let answer = answered(&response)?;
    let any = answer["changes"]
        .as_array()
        .is_some_and(|changes| !changes.is_empty())
        || answer["nextPageToken"].is_string();
    let next = answer["newStartPageToken"]
        .as_str()
        .unwrap_or(token)
        .to_owned();
    Ok(Some((any, next)))
}

/// Who is signed in: their address, or their name.
pub fn account() -> Result<String> {
    let about = get("/about?fields=user(displayName,emailAddress)")?;
    let user = &about["user"];
    Ok(user["emailAddress"]
        .as_str()
        .or_else(|| user["displayName"].as_str())
        .unwrap_or_default()
        .to_owned())
}

/// Makes a folder and answers its id.
pub fn create_folder(parent: &str, name: &str) -> Result<String> {
    let made = send(
        "POST",
        format!("{API}/files?supportsAllDrives=true&fields=id"),
        &json!({"name": name, "mimeType": FOLDER, "parents": [parent]}),
    )?;
    made["id"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| Error::unavailable("Google Drive made a folder without an id"))
}

/// Milliseconds since 1970 of a time as the API writes it (`2026-12-10T07:15:30.123Z`).
pub fn millis(time: &str) -> i64 {
    let number = |range: std::ops::Range<usize>| -> i64 {
        time.get(range)
            .and_then(|text| text.parse().ok())
            .unwrap_or(0)
    };
    if time.len() < 19 {
        return 0;
    }
    let (year, month, day) = (number(0..4), number(5..7), number(8..10));
    // Days since 1970-01-01 of a date of the Gregorian calendar.
    let shifted = if month <= 2 { year - 1 } else { year };
    let era = shifted.div_euclid(400);
    let year_of_era = shifted.rem_euclid(400);
    let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    let seconds = days * 86_400 + number(11..13) * 3600 + number(14..16) * 60 + number(17..19);
    let fraction = if time.as_bytes().get(19) == Some(&b'.') {
        number(20..23)
    } else {
        0
    };
    seconds * 1000 + fraction
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_of_the_api_become_milliseconds() {
        assert_eq!(millis("1970-01-01T00:00:00.000Z"), 0);
        assert_eq!(millis("2000-03-01T00:00:00Z"), 951_868_800_000);
        assert_eq!(millis("2026-12-10T07:15:30.123Z"), 1_796_886_930_123);
        assert_eq!(millis("not a time"), 0);
    }

    #[test]
    fn text_in_a_search_cannot_end_its_quotes() {
        assert_eq!(quoted("Ana's notes"), r"'Ana\'s notes'");
        assert_eq!(quoted(r"a\b"), r"'a\\b'");
    }

    #[test]
    fn what_google_refuses_is_told_apart_from_what_passes() {
        let body = |reason: &str| {
            format!(
                r#"{{"error": {{"message": "said so", "errors": [{{"reason": "{reason}"}}]}}}}"#
            )
        };
        assert_eq!(
            failure(403, body("userRateLimitExceeded").as_bytes()).code,
            "unavailable"
        );
        assert_eq!(
            failure(403, body("exportSizeLimitExceeded").as_bytes()).code,
            "invalid"
        );
        assert_eq!(failure(401, b"").code, "unauthorized");
        assert_eq!(failure(404, body("notFound").as_bytes()).code, "not_found");
        assert_eq!(failure(503, b"").code, "unavailable");
        assert_eq!(failure(400, body("invalid").as_bytes()).code, "invalid");
    }
}
