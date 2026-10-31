# PLUGIN.BLUETOOTH delivery

← [Publishing](INDEX.md) · [Repo README](../../README.md)

## Built

Nothing is compiled: `DISCOVERY.Engine/Docker/Dockerfile.python` copies `PLUGINS/` whole into
`apk-plugins-python:local` (python3, paho, `apk_plugin_runner`), so a change here is
`docker compose -f PODS/POD.THICK/DISCOVERY.Engine/Docker/docker-compose.yml --profile build build plugins-python-image`
and an `up` of the stack. The repo is `LikeDotAudio/APK.plugin.devices.BLUETOOTH` (private), a
submodule of APK.audio at `PODS/POD.THICK/PLUGINS/PLUGIN.BLUETOOTH`; its history was carried over
from the superproject (`PODS/POD:THICK/plugin/PLUGIN:BLUETOOTH` before 2026-10-17).

## Tested

`python3 SRC/apkaudio_bluetooth_panels_test.py` (the adapter panels). The self test runs over the
bus: `engaged` (retained) to `outgoing/selftest`, then `all` to `outgoing/selftest_run` — the
verdict lands at `incoming/selftest_result`. `plugin-includes.sh` (run by `naming.sh`) checks that
the compose file stays `x-apk-plugin: true` and on the engine's `include:` list, and that no
`Cargo.toml` here makes it a Rust plugin.

## Shipped

**In the pod** (LOOSE-bluetooth-no-runtime): `DISCOVERY.Engine/Docker/docker-compose.yml`
include:s it, and the `discovery` (or `baremetal`) profile starts `Plugin-BLUETOOTH` on
`apk-plugins-python:local`, healthchecked by that image's `apk-plugin-health`. Documents land on
the broker; no URL of its own.

## Not automated

* CI: `.github/workflows/ci.yml` is the Python twin's (no `cargo`): it runs `SRC/*test*.py`
  against the SDK's `runner/python`, so it goes green only once the published SDK carries
  `apk_plugin_runner.py` there.
* No registry, no image.
