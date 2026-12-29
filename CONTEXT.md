# View Bar YouTube

A WinRust bar widget that shows now-playing YouTube videos from a browser, recreating view-bar-spotify for youtube.com instead of Spotify.

## Language

**Bar widget**:
The now-playing overlay drawn over the WinRust taskbar (art, title, playback controls).
_Avoid_: panel, extension, plugin UI

**Source**:
The browser Windows media session the widget follows; a session counts only if it comes from a browser on the configurable browser list and is playing youtube.com.
_Avoid_: player, app, session (alone)

**Media session**:
The Windows (SMTC) session a browser exposes for the playing video: title, thumbnail, transport controls.
_Avoid_: SMTC (in prose), player state

**Enrichment**:
The online lookup of a video URL for data the media session lacks (channel name, better thumbnail), via YouTube's public oEmbed endpoint.
_Avoid_: scraping, API (unqualified)

**Mod**:
The WinRust-side file (`youtubebar` command mod) that starts and stops the widget program; the widget itself is a separate Rust process.
_Avoid_: addon, script

**Backdrop**:
The deferred optional 3D desktop layer from the original (v2 scope, out of v1).
_Avoid_: 3D mode, desktop player