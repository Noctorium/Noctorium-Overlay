> **Moved.** This is now [`overlay/`](https://github.com/Noctorium/noctorium-frontends/tree/main/overlay) in [noctorium-frontends](https://github.com/Noctorium/noctorium-frontends), with its history. This repository is archived; its builds are in [noctorium-frontend-builds](https://github.com/Noctorium/noctorium-frontend-builds/releases).

# Noctorium Electron

A front-end of Noctorium: the whole player, every service and setting, in a Electron window. It is not installed on its own: Noctorium downloads it from **Settings › Front end**, for the same version as itself, and opens it from there.

## How it works

1. **Noctorium is the engine.** It plays the music and keeps the sign-ins, the library and the queue. When it opens this front-end it serves the player's page on this computer only, behind a key, and passes the address in `NOCTORIUM_ADDRESS`.
2. **This window shows that page.** Started any other way, it says to open it from Noctorium's Settings › Front end; an address that is not on this computer is refused.
3. **Noctorium waits in the tray** while this is open, and its window comes back when this closes.

## Running and building

```bash
npm install
NOCTORIUM_ADDRESS=http://127.0.0.1:7320/?key=… npm start   # against a running Noctorium
npm test                                               # which addresses it takes
npm run dist                                           # package it for this system
NOCTORIUM_SCREENSHOT=shot.png npm start                # a picture of the window once the player is up, then quit
```

Noctorium's release has it as `noctorium-frontend-electron-<system>.zip`, with a `frontend.json` naming the program.

## License

GPL-3.0, as the rest of Noctorium.
