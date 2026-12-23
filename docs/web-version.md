# A version of the app for the browser

December 2026. The question: can the same app run in a browser, without a second user interface? The answer
is yes, but it is not a small change. This page has what a test build showed.

## The test

`cargo check --target wasm32-unknown-unknown` for each part:

| Part | Result |
|---|---|
| `lobster-store` | Two functions are missing: to read and to write at a place in a file. The engine already has a `Storage` trait for another kind of storage |
| `lobster-core` | `aws-lc-rs` has C code and does not build for this target. It gives the encryption and the random numbers |
| `lobster-app` | Stops at the two parts above, so the rest was not compiled. From the code: the app starts threads (`task.rs`), and the browser gives no simple threads |

The drawing libraries (`eframe`, `wgpu`) support the browser. We did not run the shaders of the 3D views there.

## Two ways

1. **The app in the browser reads the file.** The engine runs in the browser with a file in its private storage.
   Nobody else sees the data, and two persons cannot share it. The encryption is missing or needs another
   library.
2. **The app in the browser talks to `lobster serve`.** This is what a small business needs: one database in
   the cloud, and each person opens a web page. The app now reads snapshots directly, so it needs a layer
   between the views and the data, with one form for a file and one for the server. The server needs a
   sign-in for persons, because now it has tokens for programs.

## Recommendation

Way 2, after the first release. The layer between the views and the data comes first, because the desktop app can
then also open a database on a server. No file format changes for it.
