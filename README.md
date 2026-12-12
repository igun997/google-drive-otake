# Google Drive for Otake

A plugin for [Otake](https://github.com/igun997/otake) that keeps a folder of a Google Drive and a
folder of a workspace in step, both ways.

- A file added, changed or deleted on one side is added, changed or deleted on the other. What
  is deleted goes to the trash, in Drive and in Otake. A file of a shared folder that belongs to
  somebody else cannot be put in the trash by you: it is taken out of the folder, as Google
  Drive's own app does, and its owner keeps it.
- A file renamed or moved on one side is renamed or moved on the other. In Drive it stays the
  same file: its link, its comments, its version history and who it is shared with (needs
  Otake 0.11.0; an older Otake removes the file and sends it again).
- A file changed on both sides keeps both versions: Drive's is saved beside yours as
  `Name (conflict Google Drive 2026-12-10 140500).ext`.
- Google Docs, Sheets and Slides come as Word, Excel and PowerPoint files (drawings as PDF).
  They come one way: what you change in such a file here is not sent back.
- Everything that arrives is read and indexed by Otake like any other file: notes, PDFs, Word
  and PowerPoint files, pictures, recordings.
- The workspace's agent can search the Drive, see who a file is shared with, and sync the
  linked folders when you ask it to. Sharing a file is a change the agent proposes and a person
  applies. An MCP client gets the same tools: `google_drive_search`, `google_drive_link`,
  `google_drive_share`, `google_drive_sync`.

The plugin runs in Otake's sandbox. It reaches `www.googleapis.com`, `oauth2.googleapis.com`
and `*.googleusercontent.com`, and the folders you link, and nothing else. Otake runs the
sign-in and keeps the tokens; the plugin never holds one.

## Set up

You bring your own Google OAuth client. That takes about five minutes, once per Otake.

1. In the [Google Cloud console](https://console.cloud.google.com/) make a project (or pick
   one) and switch on the **Google Drive API** for it.
2. Under **Google Auth Platform**, fill in the consent screen. For an account outside a Google
   Workspace organisation the audience is **External**: add the accounts that will sign in as
   test users, or publish the app. While the app is in testing Google ends every sign-in after
   7 days, so publish it once it works.
3. Create an **OAuth client**:
   - for Otake on a server: type **Web application**, with the redirect address Otake shows
     beside the sign-in (`https://your-otake/api/plugins/oauth/callback`);
   - for the Otake app on your own machine: type **Desktop app**.
4. In Otake open **Settings, Plugin marketplace**, install **Google Drive**, and paste the
   client id and the client secret into its settings.
5. In the workspace's **Settings, Plugins**, switch Google Drive on, choose **Sign in**, and
   then **Link a folder**: a folder of the workspace and a folder of the Drive.

The folder of the Drive is chosen from **My Drive**, from **Shared with me** (what other people
shared with the account), or from a shared drive. Or paste its link, as the browser shows it:
`https://drive.google.com/drive/folders/…`. A sharing link and a shortcut to a folder work
too. The account that is signed in has to be able to open the folder.

The first sync fetches everything in the Drive folder and sends everything in the workspace
folder. After that a sync runs a few seconds after a change in the workspace and every five
minutes.

## What to know

- The scope it asks for is `https://www.googleapis.com/auth/drive`: without it a plugin sees
  only files it made itself. Google calls this scope restricted, which is why the OAuth client
  is your own.
- In a workspace several people share, the account that is signed in serves all of them: they
  all see the synced files. Only an admin signs in and out.
- A workspace linked to an Otake server is synced with Drive by that server, not by the app on
  each machine.
- Google does not export documents of more than 10 MB. Such a document is left out and named
  with the link; everything else syncs.
- A folder with more than 50,000 files is not linked. Link a smaller one.
- Forms, sites and shortcuts have no file form and are left in Drive.
- Two files of a Drive folder can share a name. Here the second one is `Name (2).ext`.
- A folder someone shared with you syncs with the rights they gave. Shared to view only, what
  you change here is refused by Google and shows as a failed file in the link's state.
- The pasted link, the sync tool and the tools in MCP need Otake 0.9.0 or later. On an
  earlier Otake, choose the folder from the list.

## For developers

```sh
cargo test                                   # the logic that needs no Drive
cargo build --release --target wasm32-unknown-unknown
mkdir -p dist && cp plugin.toml dist/ && cp target/wasm32-unknown-unknown/release/*.wasm dist/plugin.wasm
otake plugin test dist --fixtures tests      # the module, in Otake's sandbox, against recorded answers
```

`tests/*.json` are fixtures: the answers Google Drive gives, the calls Otake makes, and what has
to come of them. The plugin runs in the real sandbox with the real host; only the network is
replaced, so the tests need no Google account. How a plugin is written, the fixture format and
the manifest are in Otake's [plugin guide](https://github.com/igun997/otake/blob/main/docs/plugins.md).

A tag `v<version>` that matches `plugin.toml` publishes the release Otake installs and updates
from: `plugin.toml`, `plugin.wasm` and `SHA256SUMS`.

## Licence

MIT
