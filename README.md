# Virtual Stream Deck

A soundboard and Stream Deck style controller for Windows that you drive from your phone. Sounds go into your microphone through VB-Cable, so friends on Discord or in a game hear them.

Made by Maxern in association with Bythorn.

## Download

Get both files from [Releases](../../releases/latest):

- **VirtualStreamDeck.exe**: the PC app. Run it; it lives in the tray when you close the window.
- **VirtualStreamDeck.apk**: the Android app. Allow installing from your browser when asked, open it and scan code 2 in the PC app's *Connect phone* window. It stays paired, even when the PC's address changes.

No Android? Any phone can use the browser page: *Connect phone*, tab *Phone page*.

## What it does

- Boards of pads: sounds (mp3, wav, ogg, flac, mp4; up to 1 minute), pictures on pads, global hotkeys.
- Actions: open apps and websites, send key combos, media keys, type text, jump to another board.
- Ready-made Discord (mute, deafen) and OBS (stream, recording, replay) pads: bind their key once in Discord or OBS.
- Your voice mixed in, hear-it-yourself monitor, one-click VB-Cable install.
- English and Czech, any accent colour, a short tour on first start.

## Build

- PC: `cargo build --release` (Rust stable, Windows).
- Android: `gradle -p android assembleRelease` (JDK 17, Android SDK 35); signing reads `KEYSTORE_PASS` and `KEY_ALIAS` and `android/release.jks`.
- Release: push a tag `v*`; `.github/workflows/release.yml` builds both and publishes them. It needs the repository secrets `KEYSTORE_B64` and `KEYSTORE_PASS`.
