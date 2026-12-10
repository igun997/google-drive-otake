# Google Drive for Otake

The official Google Drive connector for [Otake](https://github.com/igun997/otake): it keeps a
folder of a Google Drive and a folder of an Otake workspace in step, both ways.

## Status

Not usable yet. Otake's plugin system is being designed, and this repository is where the
connector will live once there is something to build against. Nothing here can be installed
today.

## What it will do

- Sign in to a Google account from Otake's settings, on a server and in the app on your own
  machine.
- Sync a chosen Drive folder with a folder of a workspace in both directions. A file changed on
  both sides is kept twice, as Otake's own sync does.
- Run inside Otake's plugin sandbox, with access to Google's API, the folder it syncs and its
  own sign-in, and nothing else.

## Licence

MIT, as Otake.
