//! What this plugin shows in Otake: data only, drawn by Otake.

use otake_plugin_sdk::host::state;
use otake_plugin_sdk::views::{Action, Block, Context, Figure, Outcome, Rendered, View, Views};
use otake_plugin_sdk::{Error, Result};

use crate::connector::{forget_marks, kept, links};
use crate::tools::{locate, sharing};
use crate::{drive, Drive};

pub fn declared() -> Vec<View> {
    let view = |id: &str, title: &str, place: &str| View {
        id: id.to_owned(),
        title: title.to_owned(),
        place: place.to_owned(),
    };
    vec![
        view("status", "Google Drive", "status"),
        view("account", "Google Drive account", "settings"),
        view("sharing", "Sharing in Google Drive", "file"),
    ]
}

/// A number of bytes in the unit a person reads it in.
fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn text(text: impl Into<String>) -> Block {
    Block::Text { text: text.into() }
}

fn status() -> Result<Rendered> {
    let links = links()?;
    let mut files = 0;
    for link in &links {
        files += kept(&link.id)?.map_or(0, |entries| entries.len());
    }
    let line = match (links.len(), state::get::<String>("account")?) {
        (0, _) => "Google Drive: no folder is linked yet.".to_owned(),
        (folders, Some(account)) => {
            format!("Google Drive: {files} files in {folders} linked folders, as {account}.")
        }
        (folders, None) => format!("Google Drive: {files} files in {folders} linked folders."),
    };
    Ok(Rendered {
        title: "Google Drive".to_owned(),
        blocks: vec![text(line)],
        ..Rendered::default()
    })
}

fn account() -> Result<Rendered> {
    let about =
        drive::get("/about?fields=user(displayName,emailAddress),storageQuota(limit,usage)")?;
    let number = |name: &str| -> Option<u64> { about["storageQuota"][name].as_str()?.parse().ok() };
    let who = about["user"]["emailAddress"]
        .as_str()
        .or_else(|| about["user"]["displayName"].as_str())
        .unwrap_or("an account without a name");
    let mut figures = vec![Figure {
        label: "Used".to_owned(),
        value: size(number("usage").unwrap_or(0)),
        note: None,
    }];
    // An account without a limit says none.
    if let Some(limit) = number("limit") {
        figures.push(Figure {
            label: "Of".to_owned(),
            value: size(limit),
            note: None,
        });
    }
    Ok(Rendered {
        title: "Google Drive account".to_owned(),
        blocks: vec![
            text(format!("Signed in as {who}.")),
            Block::Stats { items: figures },
        ],
        fields: Vec::new(),
        actions: vec![Action {
            id: "reread".to_owned(),
            label: "Read the linked folders again".to_owned(),
            confirm: None,
            primary: false,
        }],
    })
}

fn sharing_of(path: Option<&str>) -> Result<Rendered> {
    let title = "Sharing in Google Drive".to_owned();
    let Some(path) = path else {
        return Err(Error::invalid("this view is about a file"));
    };
    let entry = match locate(path) {
        Ok(entry) => entry,
        Err(_) => {
            return Ok(Rendered {
                title,
                blocks: vec![text(
                "This file is not in a folder linked to Google Drive, or has not been synced yet.",
            )],
                ..Rendered::default()
            })
        }
    };
    let (link, people) = sharing(&entry)?;
    Ok(Rendered {
        title,
        blocks: vec![
            Block::Table {
                title: "Who can open it".to_owned(),
                columns: vec!["Who".to_owned(), "Access".to_owned()],
                rows: people
                    .into_iter()
                    .map(|(who, access)| vec![who, access])
                    .collect(),
            },
            text(format!("It opens at {link}")),
        ],
        ..Rendered::default()
    })
}

impl Views for Drive {
    fn render(&mut self, view: &str, context: &Context) -> Result<Rendered> {
        match view {
            "status" => status(),
            "account" => account(),
            "sharing" => sharing_of(context.path.as_deref()),
            other => Err(Error::not_found(format!(
                "Google Drive has no view `{other}`"
            ))),
        }
    }

    fn action(&mut self, view: &str, action: &str, _: &Context) -> Result<Outcome> {
        match (view, action) {
            ("account", "reread") => {
                forget_marks()?;
                Ok(Outcome {
                    message: Some("The next sync reads the linked folders again.".to_owned()),
                    view: None,
                })
            }
            _ => Err(Error::not_found(format!("{view} has no action `{action}`"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::size;

    #[test]
    fn sizes_are_in_the_unit_a_person_reads() {
        assert_eq!(size(512), "512 B");
        assert_eq!(size(1536), "1.5 KB");
        assert_eq!(size(15 * 1024 * 1024 * 1024), "15.0 GB");
    }
}
