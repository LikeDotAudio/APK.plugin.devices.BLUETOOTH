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
  against the SDK's `runner/python` and `contracts/python` checked out at `ref: sdk-v0.9`, the
  first tag carrying both (PLAN-3432.01). Reproduced 2026-10-31 with the tag alone: 12 pass.
* No registry, no image.
* GATT views are hardware-gated. They need BlueZ/D-Bus access in the plugin and an adapter
  that is UP with peripherals in range. On APK-Shop the adapter (MediaTek MT7925, USB
  0489:e14f) fails its firmware load (`Failed to send wmt patch dwnld (-110)`, kernel log since
  2026-10-25). `rfkill unblock` + `hciconfig hci0 up` and a `btusb`/`btmtk` reload both time
  out (2026-10-31), so it needs a full power-off, or a USB dongle as hci1. The adapter panel
  (ed88467) is done. (Was roadmap loose end LOOSE-device-panel-gaps, Bluetooth half.)

## Delivered from the 2026-10-30 audit

Part of the Python plugin image (`apk-plugins-python:local`, DISCOVERY.Engine) as `Plugin-BLUETOOTH`; code changes reach the container on the next `up-stack.sh` of the plugins (needs owner).

- **Panel builder in the runner** — the plugin calls `runner.main(..., panels=[TOKEN])`: `apk_plugin_panels` (W02, the twin of `panels.rs`, held by `RUNNER/vectors/panels.json`) presents `Gui/Panels/bluetooth-<key>`; the plugin publishes a `model` leaf and `last_online = -1` while a controller is up (empty when unverified, so its panel empties). The local `placement_of`/`Panels` copy is gone (since e900693); verified by the 5 `AdapterPanel` tests driving the runner's own `Book`.
- **Smoke: container stuck `created`** — diagnosed read-only: no start error in the daemon journal around 16:00 EDT and no restart count; a container left `created` with no start attempt is a compose `up` interrupted between create and start (a mass stop/recreate of the pod ran 15:50 EDT). No defect in this repository's code or compose: the container recreated at 20:53 EDT from the same compose is `running, healthy` (`docker inspect`), and `smoke.py` now reports the container check ✅. The remaining smoke ❌ is "commits not pushed" — needs owner (push).
- **No path into DISCOVERY.Engine** — `_load_runner` / `_load_contracts` take the runner and contracts only from PYTHONPATH or `APK_PLUGIN_RUNNER_PATH` / `APK_CONTRACTS_PYTHON_PATH`; test `test_no_path_climbs_into_another_repository`. The in-image `/src/...` command path is Kept by design (PRINCIPLES.md).
- **CI pinned** — `.github/workflows/ci.yml` checks out `APK.plugin.SDK` at `ref: sdk-v0.5` (still, 2026-10-31). Standalone CI needs an SDK tag carrying both `runner/python/apk_plugin_panels.py` (in `sdk-v0.7`/`sdk-v0.8`) and `contracts/python` (in no tag yet, up to `sdk-v0.8`) — handoff to the root's `publish_sdk.py`; publishing: needs owner. Re-checked 2026-10-31: 12 tests pass against `sdk-v0.8`'s `runner/python` with the monorepo's `contracts/python`; with the tag alone they fail on `import apkaudio_contracts`.
- **Topic roots from the runner + address test** — `TOPIC_ROOT = runner.module_topic(config, "bluetooth")`; `Addresses` tests: every leaf a sweep says is `{module_topic}/Device/<key>/<field>` with `field` in `ADAPTER_FIELDS`.
- **Shared volumes included** — compose includes `plugin-volumes.yml`; `docker compose config` byte-identical.

Tested: `PYTHONPATH=…/RUNNER/python:contracts/python python3 -m unittest discover -s SRC -p '*test*.py'` — 12 passed; `self_test('self')` verdict pass (4 pass, 1 skipped: no sysfs device check at self depth).
- **CI on `sdk-v0.9`** (PLAN-3432.01) — `.github/workflows/ci.yml` checks out `APK.plugin.SDK` at `ref: sdk-v0.9`, which ships `contracts/python` beside `runner/python` (with `apk_plugin_panels.py`). Verified 2026-10-31: `git archive HEAD` plus a clone of `sdk-v0.9` alone, the workflow's command (`APK_PLUGIN_RUNNER_PATH=.sdk/runner/python APK_CONTRACTS_PYTHON_PATH=.sdk/contracts/python python3 -m unittest discover -s SRC -p '*test*.py'`) — 12 pass. Goes green on GitHub once this commit is pushed.
