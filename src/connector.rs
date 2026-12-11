//! The connector: what the linked Drive folder holds, and single files moved to and from it.
//! Otake compares and decides; nothing here judges which side wins.
//!
//! A whole folder is read once and kept in the plugin's store. Later listings ask Drive only
//! whether anything changed since, and read the folder again when something did.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use otake_plugin_sdk::connector::{Connector, Entry, Link, RemoteFolder, Stored, Upload};
use otake_plugin_sdk::host::http::{encode, Request};
use otake_plugin_sdk::host::state;
use otake_plugin_sdk::{json, serde_json, Error, Result};
use serde::{Deserialize, Serialize};

use crate::drive::{self, API, UPLOAD};
use crate::Drive;

/// Entries kept under one key of the store, which takes values of up to 1 MiB.
const CHUNK: usize = 1500;
/// More files than this in one linked folder are not synced: link a smaller folder.
const MAX_FILES: usize = 50_000;

/// What is kept about a linked folder beside its entries.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Tree {
    /// How many keys hold its entries.
    chunks: usize,
    /// The folders of Drive by their path in the link; `""` is the linked folder itself.
    folders: BTreeMap<String, String>,
}

fn key(what: &str, link: &str) -> String {
    format!("{what}:{link}")
}

fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

fn extension(path: &str) -> &str {
    split(path)
        .1
        .rsplit_once('.')
        .map_or("", |(_, extension)| extension)
}

/// A name of Drive as the name of a file here: Drive allows what a file system does not.
fn clean(name: &str) -> String {
    let mut cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\') {
                '-'
            } else {
                c
            }
        })
        .collect();
    cleaned = cleaned.trim().to_owned();
    // Otake leaves files that start with a dot alone.
    if cleaned.starts_with('.') {
        cleaned.replace_range(0..1, "_");
    }
    if cleaned.is_empty() {
        cleaned = "Untitled".to_owned();
    }
    cleaned
}

/// Drive lets two files of a folder share a name. Here the second one is `Name (2).ext`.
fn unique(name: String, used: &mut BTreeSet<String>) -> String {
    if used.insert(name.to_lowercase()) {
        return name;
    }
    let (stem, dot_extension) = match name.rfind('.') {
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name.as_str(), ""),
    };
    (2..)
        .map(|n| format!("{stem} ({n}){dot_extension}"))
        .find(|candidate| used.insert(candidate.to_lowercase()))
        .unwrap_or(name.clone())
}

/// Reads a folder of Drive and everything below it.
fn scan(root: &str) -> Result<(Vec<Entry>, BTreeMap<String, String>)> {
    let mut entries = Vec::new();
    let mut folders = BTreeMap::from([(String::new(), root.to_owned())]);
    let mut queue = VecDeque::from([(root.to_owned(), String::new())]);
    while let Some((id, path)) = queue.pop_front() {
        let mut used = BTreeSet::new();
        for file in drive::children(&id, false)? {
            let export = drive::export_of(&file.mime_type);
            let name = match export {
                Some((extension, _)) => format!("{}.{extension}", clean(&file.name)),
                // Forms, sites, shortcuts: Google keeps them in its own form only.
                None if !file.is_folder()
                    && file.mime_type.starts_with("application/vnd.google-apps.") =>
                {
                    continue;
                }
                None => clean(&file.name),
            };
            let here = join(&path, &unique(name, &mut used));
            if file.is_folder() {
                folders.insert(here.clone(), file.id.clone());
                queue.push_back((file.id, here));
                continue;
            }
            if entries.len() >= MAX_FILES {
                return Err(Error::invalid(format!(
                    "this folder holds more than {MAX_FILES} files: link a smaller one"
                )));
            }
            entries.push(Entry {
                version: file.version(),
                size: file.bytes(),
                modified: drive::millis(&file.modified_time),
                sha256: file.sha256_checksum,
                read_only: export.is_some(),
                id: file.id,
                path: here,
            });
        }
    }
    Ok((entries, folders))
}

/// The entries of a link as they were last read, if they were.
pub fn kept(link: &str) -> Result<Option<Vec<Entry>>> {
    let Some(tree) = state::get::<Tree>(&key("tree", link))? else {
        return Ok(None);
    };
    let mut entries = Vec::new();
    for chunk in 0..tree.chunks {
        match state::get::<Vec<Entry>>(&format!("{}:{chunk}", key("entries", link)))? {
            Some(part) => entries.extend(part),
            None => return Ok(None),
        }
    }
    Ok(Some(entries))
}

fn keep(link: &str, entries: &[Entry], folders: BTreeMap<String, String>) -> Result<()> {
    let before = state::get::<Tree>(&key("tree", link))?.map_or(0, |tree| tree.chunks);
    let chunks = entries.len().div_ceil(CHUNK);
    for (index, part) in entries.chunks(CHUNK).enumerate() {
        state::set(&format!("{}:{index}", key("entries", link)), &part)?;
    }
    for stale in chunks..before {
        state::delete(&format!("{}:{stale}", key("entries", link)))?;
    }
    state::set(&key("tree", link), &Tree { chunks, folders })
}

/// The links this plugin was asked about, with the folder of the workspace each joins.
pub fn links() -> Result<Vec<Link>> {
    Ok(state::get("links")?.unwrap_or_default())
}

fn remember(link: &Link) -> Result<()> {
    let mut links = links()?;
    if links.iter().any(|known| known == link) {
        return Ok(());
    }
    links.retain(|known| known.id != link.id);
    links.push(link.clone());
    state::set("links", &links)
}

/// Has the next listing of every link read its folder again.
pub fn forget_marks() -> Result<()> {
    for link in links()? {
        state::delete(&key("cursor", &link.id))?;
    }
    Ok(())
}

/// The id of the folder at `path` of the link, made in Drive when it is not there.
fn folder_id(link: &Link, path: &str) -> Result<String> {
    let mut tree = state::get::<Tree>(&key("tree", &link.id))?.unwrap_or_default();
    tree.folders
        .entry(String::new())
        .or_insert_with(|| link.remote.id.clone());
    if let Some(id) = tree.folders.get(path) {
        return Ok(id.clone());
    }
    let mut at = String::new();
    let mut id = link.remote.id.clone();
    for name in path.split('/') {
        at = join(&at, name);
        id = match tree.folders.get(&at) {
            Some(known) => known.clone(),
            None => {
                // Made in Drive since the folder was last read, or not there yet.
                let there = drive::children(&id, true)?
                    .into_iter()
                    .find(|folder| clean(&folder.name) == name)
                    .map(|folder| folder.id);
                let made = match there {
                    Some(id) => id,
                    None => drive::create_folder(&id, name)?,
                };
                tree.folders.insert(at.clone(), made.clone());
                made
            }
        };
    }
    state::set(&key("tree", &link.id), &tree)?;
    Ok(id)
}

/// The place in the folder list that holds what other people shared with the account. Not a
/// folder of Drive: it is opened and chosen from, never linked.
const SHARED: &str = "shared-with-me";

impl Connector for Drive {
    fn browse(&mut self, parent: Option<&str>) -> Result<Vec<RemoteFolder>> {
        let Some(parent) = parent else {
            let mut top = vec![
                RemoteFolder::new("root", "My Drive"),
                RemoteFolder::container(SHARED, "Shared with me"),
            ];
            // Shared drives, for an account that has any.
            if let Ok(shared) = drive::get("/drives?pageSize=100&fields=drives(id,name)") {
                for drive in shared["drives"].as_array().into_iter().flatten() {
                    if let (Some(id), Some(name)) = (drive["id"].as_str(), drive["name"].as_str()) {
                        top.push(RemoteFolder::new(id, name));
                    }
                }
            }
            return Ok(top);
        };
        let folders = if parent == SHARED {
            drive::shared_folders()?
        } else {
            drive::children(parent, true)?
        };
        Ok(folders
            .into_iter()
            .map(|folder| RemoteFolder::new(folder.id, folder.name))
            .collect())
    }

    fn find(&mut self, address: &str) -> Result<RemoteFolder> {
        let id = drive::folder_id_of(address).ok_or_else(|| {
            Error::invalid(
                "This is not a link to a Google Drive folder. Open the folder in Google Drive and paste the address the browser shows: it starts with https://drive.google.com/drive/folders/",
            )
        })?;
        let closed = |e: Error| {
            if e.code == "not_found" {
                Error::not_found(
                    "Google Drive shows no such folder to the account that is signed in. Ask for the folder to be shared with that account, or sign in with the one that has it.",
                )
            } else {
                e
            }
        };
        let (mut id, mut name, mut kind, mut trashed, target) =
            drive::named(&id).map_err(closed)?;
        // A shortcut to a folder stands for the folder.
        if kind == drive::SHORTCUT {
            let target = target
                .ok_or_else(|| Error::invalid(format!("The shortcut {name} points nowhere.")))?;
            (id, name, kind, trashed, _) = drive::named(&target).map_err(closed)?;
        }
        if kind != drive::FOLDER {
            return Err(Error::invalid(format!(
                "{name} is a file, not a folder. Paste the link of the folder it is in."
            )));
        }
        if trashed {
            return Err(Error::invalid(format!(
                "{name} is in the trash of Google Drive."
            )));
        }
        Ok(RemoteFolder::new(id, name))
    }

    fn list(&mut self, link: &Link) -> Result<Vec<Entry>> {
        if link.remote.id == SHARED {
            return Err(Error::invalid(
                "Shared with me is not a folder. Open it and choose a folder in it.",
            ));
        }
        remember(link)?;
        let mark = key("cursor", &link.id);
        if let Some(token) = state::get::<String>(&mark)? {
            if let Some((false, next)) = drive::changed_since(&token)? {
                if let Some(entries) = kept(&link.id)? {
                    if next != token {
                        state::set(&mark, &next)?;
                    }
                    return Ok(entries);
                }
            }
        }
        // The mark is taken before reading, so that a change made meanwhile is not missed.
        let start = drive::start_token()?;
        let (entries, folders) = scan(&link.remote.id)?;
        keep(&link.id, &entries, folders)?;
        state::set(&mark, &start)?;
        Ok(entries)
    }

    fn fetch(&mut self, _link: &Link, entry: &Entry, to: &str) -> Result<()> {
        let id = encode(&entry.id);
        let address = if entry.read_only {
            format!(
                "{API}/files/{id}/export?mimeType={}",
                encode(drive::export_type(extension(&entry.path)))
            )
        } else {
            format!("{API}/files/{id}?alt=media&supportsAllDrives=true")
        };
        let fetched = Request::get(address).auth().download(to)?;
        if (200..300).contains(&fetched.status) {
            Ok(())
        } else {
            Err(drive::failure(fetched.status, &fetched.body))
        }
    }

    fn store(&mut self, link: &Link, upload: &Upload) -> Result<Stored> {
        let (folder, name) = split(&upload.path);
        let fields = encode("id,md5Checksum,modifiedTime");
        let begin = match &upload.id {
            // In place of a file that is there: only when it still is what Otake saw.
            Some(id) => {
                if let Some(base) = &upload.base {
                    let now = drive::file(id)?;
                    if now.trashed || now.version() != *base {
                        return Err(Error::conflict(format!(
                            "{} changed in Google Drive meanwhile",
                            upload.path
                        )));
                    }
                }
                Request::new(
                    "PATCH",
                    format!(
                        "{UPLOAD}/files/{}?uploadType=resumable&supportsAllDrives=true&fields={fields}",
                        encode(id)
                    ),
                )
                .json(&json!({}))?
            }
            None => {
                let parent = folder_id(link, folder)?;
                Request::post(format!(
                    "{UPLOAD}/files?uploadType=resumable&supportsAllDrives=true&fields={fields}"
                ))
                .json(&json!({"name": name, "parents": [parent]}))?
            }
        };
        // Google answers with an address for the content, which is then sent in one piece.
        let begun = begin
            .auth()
            .header("x-upload-content-length", upload.size.to_string())
            .send()?;
        if !begun.ok() {
            return Err(drive::failure(begun.status, &begun.body));
        }
        let session = begun
            .headers
            .get("location")
            .ok_or_else(|| Error::unavailable("Google Drive gave no address to upload to"))?;
        let sent = Request::new("PUT", session.clone())
            .auth()
            .upload(&upload.from)?;
        let file: drive::File = serde_json::from_value(drive::answered(&sent)?).map_err(|e| {
            Error::unavailable(format!("Google Drive answered something else: {e}"))
        })?;
        Ok(Stored {
            version: file.version(),
            id: file.id,
        })
    }

    fn remove(&mut self, _link: &Link, entry: &Entry) -> Result<()> {
        match drive::file(&entry.id) {
            Ok(now) if now.trashed => return Ok(()),
            Ok(now) if now.version() != entry.version => {
                return Err(Error::conflict(format!(
                    "{} changed in Google Drive meanwhile",
                    entry.path
                )))
            }
            Ok(_) => {}
            Err(gone) if gone.code == "not_found" => return Ok(()),
            Err(e) => return Err(e),
        }
        let address = format!(
            "{API}/files/{}?supportsAllDrives=true&fields=id",
            encode(&entry.id)
        );
        let trashed = Request::new("PATCH", address.clone())
            .auth()
            .json(&json!({"trashed": true}))?
            .send()?;
        if trashed.ok() {
            return Ok(());
        }
        if !drive::not_the_owner(trashed.status, &trashed.body) {
            return Err(drive::failure(trashed.status, &trashed.body));
        }
        // Somebody else's file in a folder this account may edit: only its owner can put it
        // in the trash. It is taken out of the folder instead, as Drive's own app does when
        // such a file is removed: it is gone from the folder for everyone, and its owner
        // keeps it.
        let folders = drive::placed(&entry.id)?.parents;
        if folders.is_empty() {
            return Err(drive::failure(trashed.status, &trashed.body));
        }
        drive::send(
            "PATCH",
            format!("{address}&removeParents={}", encode(&folders.join(","))),
            &json!({}),
        )
        .map(drop)
    }

    fn rename(&mut self, link: &Link, entry: &Entry, to: &str) -> Result<Stored> {
        // An export has a name of ours (the document's, with an extension): it is not renamed
        // from here.
        if entry.read_only {
            return Err(Error::invalid(format!(
                "{} is a document Google keeps in its own form: rename it in Google Drive",
                entry.path
            )));
        }
        let now = drive::placed(&entry.id)?;
        if now.trashed || now.version() != entry.version {
            return Err(Error::conflict(format!(
                "{} changed in Google Drive meanwhile",
                entry.path
            )));
        }
        let (folder, name) = split(to);
        let mut address = format!(
            "{API}/files/{}?supportsAllDrives=true&fields={}",
            encode(&entry.id),
            encode("id,md5Checksum,modifiedTime")
        );
        // Another folder: the file is put there and taken out of where it is. Its id, its
        // address, its history and who it is shared with stay.
        if folder != split(&entry.path).0 {
            let into = folder_id(link, folder)?;
            if !now.parents.contains(&into) {
                address.push_str(&format!(
                    "&addParents={}&removeParents={}",
                    encode(&into),
                    encode(&now.parents.join(","))
                ));
            }
        }
        let moved = drive::send("PATCH", address, &json!({"name": name}))?;
        let file: drive::File = serde_json::from_value(moved).map_err(|e| {
            Error::unavailable(format!("Google Drive answered something else: {e}"))
        })?;
        Ok(Stored {
            version: file.version(),
            id: file.id,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_drive_become_names_of_files() {
        assert_eq!(clean("Q3 / plan"), "Q3 - plan");
        assert_eq!(clean("  spaced  "), "spaced");
        assert_eq!(clean(".hidden"), "_hidden");
        assert_eq!(clean(""), "Untitled");
    }

    #[test]
    fn two_files_with_one_name_get_two_names() {
        let mut used = BTreeSet::new();
        assert_eq!(unique("Notes.md".to_owned(), &mut used), "Notes.md");
        assert_eq!(unique("Notes.md".to_owned(), &mut used), "Notes (2).md");
        // A file system that ignores case would see these as one.
        assert_eq!(unique("notes.md".to_owned(), &mut used), "notes (3).md");
        assert_eq!(unique("README".to_owned(), &mut used), "README");
        assert_eq!(unique("README".to_owned(), &mut used), "README (2)");
    }

    #[test]
    fn an_address_of_a_folder_gives_its_id() {
        let id = "1C727nf44ktZ5B6KnS3nn5lbgV0DBczUU";
        for address in [
            "https://drive.google.com/drive/folders/1C727nf44ktZ5B6KnS3nn5lbgV0DBczUU",
            "https://drive.google.com/drive/folders/1C727nf44ktZ5B6KnS3nn5lbgV0DBczUU?usp=sharing",
            "https://drive.google.com/drive/u/1/folders/1C727nf44ktZ5B6KnS3nn5lbgV0DBczUU",
            "https://drive.google.com/drive/mobile/folders/1C727nf44ktZ5B6KnS3nn5lbgV0DBczUU#grid",
            "https://drive.google.com/open?id=1C727nf44ktZ5B6KnS3nn5lbgV0DBczUU",
            "https://drive.google.com/folderview?usp=sharing&id=1C727nf44ktZ5B6KnS3nn5lbgV0DBczUU",
            "drive.google.com/drive/folders/1C727nf44ktZ5B6KnS3nn5lbgV0DBczUU",
            "  1C727nf44ktZ5B6KnS3nn5lbgV0DBczUU\n",
        ] {
            assert_eq!(
                drive::folder_id_of(address).as_deref(),
                Some(id),
                "{address}"
            );
        }
        assert_eq!(
            drive::folder_id_of("https://drive.google.com/drive/my-drive").as_deref(),
            Some("root")
        );
        for address in [
            "",
            "https://example.com/drive/folders/1C727nf44ktZ5B6KnS3nn5lbgV0DBczUU",
            "https://drive.google.com/drive/shared-with-me",
            "https://drive.google.com/drive/folders/",
            "https://drive.google.com/drive/folders/has spaces in it",
            "my folder",
        ] {
            assert_eq!(drive::folder_id_of(address), None, "{address}");
        }
    }
}
