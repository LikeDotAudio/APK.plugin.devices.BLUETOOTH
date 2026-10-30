# PLUGIN.BLUETOOTH delivery

← [Publishing](INDEX.md) · [Repo README](../../README.md)

## Built

Nothing is compiled. The repo is `LikeDotAudio/APK.plugin.devices.BLUETOOTH` (private), a
submodule of APK.audio at `PODS/POD.THICK/PLUGINS/PLUGIN.BLUETOOTH`; its history was carried over
from the superproject (`PODS/POD:THICK/plugin/PLUGIN:BLUETOOTH` before 2026-10-17).

## Tested

No tests. `python3 -m py_compile SRC/apkaudio_bluetooth.py` is the only check that applies.
`plugin-includes.sh` (run by `naming.sh`) checks that the compose file stays `x-apk-standalone`
and off the engine's `include:` list, and that no `Cargo.toml` here makes it a Rust plugin.

## Shipped

**Not shipped in the pod.** The compose file extends the shared plugin image, which cannot run
Python, so `up` today crash-loops; it is kept stand-alone (`x-apk-standalone`) and run on the host
by hand (see [ARCHITECTURE.md](../%F0%9F%A7%A9Manual%20and%20Artifacts/ARCHITECTURE.md)). To ship it:
give it an image with `python3` + `paho-mqtt` and the script at `/app/SRC`, then flip the marker to
`x-apk-plugin: true` and add it to `DISCOVERY.Engine/Docker/docker-compose.yml`'s `include:`.
Documents land on the broker; no URL of its own.

## Not automated

* No CI.
* No registry, no image.
