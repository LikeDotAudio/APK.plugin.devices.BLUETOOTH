// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! The agent: the raw monitor thread, the MQTT session and the sweep loop that
//! publishes controllers and peers. Split out of `lib.rs` (ROAD-3758).

use super::*;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use apkaudio_contracts::presence::Presence;
use rumqttc::{Event, LastWill, Packet, QoS};

/// The raw monitor: open it, feed the book, say how it went.
pub(crate) fn start_monitor(book: Arc<Mutex<hci::RawBook>>, state: Arc<Mutex<String>>) {
    std::thread::spawn(move || {
        let monitor = match hci::Monitor::open() {
            Ok(m) => m,
            Err(why) => {
                apk_plugin_runner::elog!(warn, "⚠️  [bluetooth] raw monitor off: {why}");
                *state.lock().unwrap_or_else(|e| e.into_inner()) = format!("off: {why}");
                return;
            }
        };
        *state.lock().unwrap_or_else(|e| e.into_inner()) = "on".into();
        let mut buf = vec![0u8; 65536];
        loop {
            match monitor.next(&mut buf) {
                Ok((op, index, len)) => {
                    // TRAFFIC, counted for the loopback telemetry (ROAD-3478):
                    // one frame off the kernel's HCI monitor channel.
                    apk_plugin_runner::loopback::packet_received();
                    book.lock().unwrap_or_else(|e| e.into_inner()).observe(op, index, &buf[..len], Instant::now())
                }
                Err(why) => {
                    *state.lock().unwrap_or_else(|e| e.into_inner()) = format!("stopped: {why}");
                    return;
                }
            }
        }
    });
}

/// (topic, payload, retain) — the agent-state publications, kept to replay on reconnect.
pub(crate) type Retained = (String, Vec<u8>, bool);

pub(crate) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The agent: blocking, run on its own thread by the runner.
pub fn run_bluetooth_agent(mqtt_host: &str, mqtt_port: u16) {
    let settings = match Settings::load() {
        Ok(s) => s,
        Err(why) => {
            apk_plugin_runner::elog!(error, "🛑 [bluetooth] {why}");
            apk_plugin_runner::loopback::fatal(why);
            return;
        }
    };
    if let Err(why) = companies::install(settings.company_ids_file.as_deref()) {
        apk_plugin_runner::elog!(warn, "⚠️  [bluetooth] company_ids_file not read, the compiled-in SIG registry stands: {why}");
    }
    if let Err(why) = uuids::install(settings.uuids_file.as_deref()) {
        apk_plugin_runner::elog!(warn, "⚠️  [bluetooth] uuids_file not read, the compiled-in SIG UUIDs stand: {why}");
    }
    // ROAD-3635: the two registry files are refreshed by the plugin itself.
    let registry_status = Arc::new(Mutex::new(String::new()));
    refresh::start(
        settings.registry_source.clone(),
        settings.company_ids_file.clone(),
        settings.uuids_file.clone(),
        settings.registry_refresh,
        registry_status.clone(),
    );
    // ROAD-3636: the maker of a PUBLIC address's OUI. Non-blocking: a name
    // appears a sweep or two after the peer does (LIB.MAC_LOOKUP's budget).
    let vendors = apkaudio_maclookup::MacVendors::start();
    let root = topic_root();
    let scan_state = format!("{root}/Scan/State");
    let command_topic = format!("{root}/outgoing/command");
    let reply_topic = format!("{root}/incoming/reply");

    let raw = Arc::new(Mutex::new(hci::RawBook::default()));
    let monitor_state = Arc::new(Mutex::new(String::from("off (raw_monitor = off)")));
    if settings.raw_monitor {
        *lock(&monitor_state) = "opening".into();
        start_monitor(raw.clone(), monitor_state.clone());
    }

    let mut options = rumqttc::MqttOptions::new(format!("apkaudio-bluetooth-{}", std::process::id()), mqtt_host, mqtt_port);
    options.set_keep_alive(Duration::from_secs(30));
    // A process that dies cannot say it stopped: the broker says it for it.
    // `idle`, the scan-episode word; the death itself is the runner's
    // `incoming/state = unavailable`.
    options.set_last_will(LastWill::new(scan_state.clone(), "idle", QoS::AtLeastOnce, true));
    if let Some((username, password)) = apkaudio_contracts::broker_auth::credentials() {
        options.set_credentials(username, password);
    }
    let (client, mut connection) = rumqttc::Client::new(options, 1024);

    let bus: Arc<Mutex<Option<bluez::Bluez>>> = Arc::new(Mutex::new(None));
    let discovery = Arc::new(Mutex::new(command::Discovery::default()));
    let agent_state: Arc<Mutex<Vec<Retained>>> = Arc::new(Mutex::new(Vec::new()));

    {
        let client = client.clone();
        let root = root.clone();
        let scan_state = scan_state.clone();
        let bus = bus.clone();
        let discovery = discovery.clone();
        let agent_state = agent_state.clone();
        let interval = settings.scan_interval.as_secs();
        std::thread::spawn(move || {
            apkaudio_contracts::broker_backoff::drain(
                self_test::MODULE,
                connection.iter(),
                |e| matches!(e, rumqttc::ConnectionError::ConnectionRefused(_)),
                |event| match event {
                    Event::Incoming(Packet::ConnAck(_)) => {
                        // `scanning` on every connect, after the will a reconnect re-arms.
                        apk_plugin_runner::loopback::published(client.try_publish(scan_state.clone(), QoS::AtLeastOnce, true, "scanning").is_ok());
                        apk_plugin_runner::loopback::published(client.try_publish(
                            format!("{root}/Scan/Log"),
                            QoS::AtMostOnce,
                            false,
                            format!("Bluetooth sweep active, every {interval}s"),
                        ).is_ok());
                        for (topic, payload, retain) in lock(&agent_state).iter() {
                            apk_plugin_runner::loopback::published(client.try_publish(topic.clone(), QoS::AtLeastOnce, *retain, payload.clone()).is_ok());
                        }
                        // The broker replays anything retained under these;
                        // the handler below clears it.
                        let _ = client.try_subscribe(format!("{root}/Device/+/+"), QoS::AtLeastOnce);
                        let _ = client.try_subscribe(format!("{root}/Peer/+/+"), QoS::AtLeastOnce);
                        let _ = client.try_subscribe(command_topic.clone(), QoS::AtLeastOnce);
                    }
                    Event::Incoming(Packet::Publish(p)) => {
                        if is_stale_retained(&root, &p.topic, p.retain, &p.payload) {
                            eprintln!("🧹 [bluetooth] clearing stale retained {}", p.topic);
                            apk_plugin_runner::loopback::published(client.try_publish(p.topic.clone(), QoS::AtLeastOnce, true, Vec::<u8>::new()).is_ok());
                        } else if p.topic == command_topic && !p.retain {
                            let client = client.clone();
                            let reply_topic = reply_topic.clone();
                            let bus = bus.clone();
                            let discovery = discovery.clone();
                            // Its own thread: a pairing can take seconds and the
                            // event loop must keep draining.
                            std::thread::spawn(move || {
                                let answer = match command::parse(&p.payload) {
                                    Err(why) => command::reply(None, None, false, &why),
                                    Ok(cmd) => {
                                        let bz = lock(&bus).clone();
                                        match bz {
                                            None => command::reply(Some(&cmd), None, false, "BlueZ is not reachable on this host"),
                                            Some(bz) => match command::execute(&bz, &cmd, &discovery) {
                                                Ok((adapter, detail)) => command::reply(Some(&cmd), Some(&adapter), true, &detail),
                                                Err(why) => command::reply(Some(&cmd), None, false, &why),
                                            },
                                        }
                                    }
                                };
                                apk_plugin_runner::loopback::published(client.publish(reply_topic, QoS::AtLeastOnce, false, answer.to_string()).is_ok());
                            });
                        }
                    }
                    _ => {}
                },
            );
        });
    }

    {
        let client = client.clone();
        let bus = bus.clone();
        let discovery = discovery.clone();
        apk_plugin_runner::at_stop("bluetooth", move || {
            // Discovery this process opened is closed; fields were never
            // retained, so only the retained state needs saying.
            if let Some(bz) = lock(&bus).clone() {
                for path in lock(&discovery).started.drain() {
                    let _ = bz.stop_discovery(&path);
                }
            }
            apk_plugin_runner::loopback::published(client.publish(scan_state, QoS::AtLeastOnce, true, "idle").is_ok());
            std::thread::sleep(Duration::from_millis(300));
            let _ = client.disconnect();
        });
    }

    let mut heard = Heard::default();
    let mut controllers_known: HashSet<String> = HashSet::new();
    let mut presence = Presence::new();
    let mut said: Option<(String, Instant)> = None;
    let mut bluez_why = String::new();
    let mut discovery_errors: HashMap<String, String> = HashMap::new();
    // ROAD-3634: since when each adapter has refused with InProgress, which
    // were power-cycled this episode, and the last such cycle in words.
    let mut stuck_since: HashMap<String, Instant> = HashMap::new();
    let mut unstuck: HashSet<String> = HashSet::new();
    let mut unstick_note = String::new();
    loop {
        let now = Instant::now();
        let controllers = hci::controllers(settings.adapter.as_deref(), SYSFS);

        // BlueZ: (re)connect, then one snapshot. Either failing is "absent",
        // said once in the detail, retried every sweep.
        if lock(&bus).is_none() {
            match bluez::Bluez::connect() {
                Ok(bz) => *lock(&bus) = Some(bz),
                Err(why) => bluez_why = format!("no system bus: {why}"),
            }
        }
        let bz = lock(&bus).clone();
        let snap = match bz.as_ref().map(|b| b.snapshot()) {
            Some(Ok(s)) => {
                // TRAFFIC (ROAD-3478): BlueZ answered this sweep's snapshot.
                apk_plugin_runner::loopback::packet_received();
                bluez_why.clear();
                Some(s)
            }
            Some(Err(why)) => {
                bluez_why = format!("BlueZ: {why}");
                *lock(&bus) = None;
                None
            }
            None => None,
        };

        // Hold discovery open where it is wanted and the controller is powered.
        if let (Some(bz), Some(snap)) = (&bz, &snap) {
            let mut d = lock(&discovery);
            for a in snap.adapters.iter().filter(|a| controllers.iter().any(|c| c.adapter == a.adapter)) {
                if a.discovering == Some(true) {
                    stuck_since.remove(&a.adapter);
                    unstuck.remove(&a.adapter);
                }
                let want = d.wanted.get(&a.adapter).copied().unwrap_or(settings.discover);
                if want && a.powered == Some(true) && a.discovering != Some(true) {
                    match bz.start_discovery(&a.path) {
                        Ok(()) => {
                            d.started.insert(a.path.clone());
                            discovery_errors.remove(&a.adapter);
                            stuck_since.remove(&a.adapter);
                            unstuck.remove(&a.adapter);
                        }
                        Err(why) => {
                            if discovery_errors.get(&a.adapter) != Some(&why) {
                                apk_plugin_runner::elog!(warn, "⚠️  [bluetooth] {}: discovery not started: {why}", a.adapter);
                            }
                            if is_in_progress(&why) {
                                let since = *stuck_since.entry(a.adapter.clone()).or_insert(now);
                                let connected = snap.peers.iter().any(|p| p.adapter == a.adapter && p.connected == Some(true));
                                if unstick_due(since, now, settings.discovery_unstick, a.discovering, connected, unstuck.contains(&a.adapter)) {
                                    let off = bz.set_powered(&a.path, false);
                                    std::thread::sleep(Duration::from_secs(1));
                                    let on = bz.set_powered(&a.path, true);
                                    let waited = now.saturating_duration_since(since).as_secs();
                                    unstick_note = match (off, on) {
                                        (Ok(()), Ok(())) => format!(
                                            "{} power-cycled at unix {} after {waited}s of InProgress, nothing connected",
                                            a.adapter,
                                            unix_now()
                                        ),
                                        (off, on) => format!(
                                            "{} power cycle after {waited}s of InProgress failed: off {}, on {}",
                                            a.adapter,
                                            off.err().unwrap_or_else(|| "ok".into()),
                                            on.err().unwrap_or_else(|| "ok".into())
                                        ),
                                    };
                                    eprintln!("🔁 [bluetooth] {unstick_note}");
                                    d.started.remove(&a.path);
                                    unstuck.insert(a.adapter.clone());
                                }
                            } else {
                                stuck_since.remove(&a.adapter);
                            }
                            discovery_errors.insert(a.adapter.clone(), why);
                        }
                    }
                } else if !want && d.started.contains(&a.path) && a.discovering == Some(true) {
                    let _ = bz.stop_discovery(&a.path);
                    d.started.remove(&a.path);
                }
            }
        }

        let (tally, adv) = {
            let mut book = lock(&raw);
            book.prune(now, settings.peer_expire);
            (book.tally.clone(), book.adv.clone())
        };
        heard.update(snap.as_ref().map(|s| s.peers.as_slice()).unwrap_or_default(), &adv, now);
        heard.prune(now, settings.peer_expire);
        let mut views = peer_views(snap.as_ref(), &adv, &heard, &controllers, now, settings.peer_expire);
        for v in views.iter_mut().filter(|v| is_public(v)) {
            v.oui_vendor = vendors.vendor(&v.address);
        }
        let unix = unix_now();
        let live: Vec<String> = views.iter().map(|v| v.address.clone()).collect();
        for v in &mut views {
            v.online_since = presence.since(&v.address, unix);
        }
        let known: Vec<String> = snap.as_ref().map(|s| s.peers.iter().map(|p| p.address.clone()).collect()).unwrap_or_default();
        // The runner's presence (ROAD-3437): seen for every peer heard this
        // sweep, gone for one that stopped. No detail prefix: nothing under
        // Peer/ is retained here (UNREACHABLE IS DEAD, above).
        // A peer at one of this box's own controller addresses (hci1 hearing
        // hci0) would share the controller's id; the controller is the record.
        let own = |a: &str| controllers.iter().any(|c| c.address.eq_ignore_ascii_case(a));
        for v in views.iter().filter(|v| !own(&v.address)) {
            apk_plugin_runner::presence::seen(&peer_sighting(v), None);
        }
        for gone in known.iter().chain(adv.keys()).filter(|a| !live.contains(a)) {
            if presence.knows(gone) && !own(gone) {
                apk_plugin_runner::presence::gone(&peer_gone_id(gone));
            }
            presence.forget(gone);
        }

        let mut leaves = Vec::new();
        let mut controllers_now: HashSet<String> = HashSet::new();
        for c in &controllers {
            let adapter = snap.as_ref().and_then(|s| s.adapters.iter().find(|a| a.adapter == c.adapter));
            let bonds: Vec<String> = snap
                .as_ref()
                .map(|s| {
                    s.peers
                        .iter()
                        .filter(|p| p.adapter == c.adapter && (p.paired == Some(true) || p.bonded == Some(true)))
                        .map(|p| p.address.clone())
                        .collect()
                })
                .unwrap_or_default();
            let heard_here = views.iter().filter(|v| v.adapter == c.adapter).count();
            let these = controller_leaves(c, adapter, tally.get(&c.adapter), heard_here, &bonds);
            // Every controller the kernel answers for (up or down) is sighted
            // each sweep (ROAD-3437 step 3); unknown is not verified, so not.
            if c.up.is_some() {
                let sighting = controller_sighting(c, &these);
                apk_plugin_runner::presence::seen(&sighting, None);
                controllers_now.insert(sighting.device_id());
            }
            leaves.extend(these);
        }
        for gone in controllers_known.difference(&controllers_now) {
            apk_plugin_runner::presence::gone(gone);
        }
        controllers_known = controllers_now;
        for v in &views {
            leaves.extend(peer_leaves(v));
        }
        for (topic, payload) in leaves {
            apk_plugin_runner::loopback::published(client.publish(format!("{root}/{topic}"), QoS::AtMostOnce, false, payload).is_ok());
        }

        // The agent state, restated every RESTATE or when it changes.
        let up = controllers.iter().filter(|c| c.up == Some(true)).count();
        let bluez_word = if snap.is_some() { "bluez present".to_string() } else { bluez_why.clone() };
        let stuck: Vec<String> = stuck_since
            .iter()
            .map(|(a, t)| format!("{a} refused discovery (InProgress) for {}s", now.saturating_duration_since(*t).as_secs()))
            .collect();
        let registry = lock(&registry_status).clone();
        let detail = format!(
            "{} controller(s), {up} up; {}; raw monitor {}; {} peer(s) heard; sweep every {}s; SIG registry {} companies, {} UUIDs{}{}{}",
            controllers.len(),
            bluez_word,
            lock(&monitor_state),
            views.len(),
            settings.scan_interval.as_secs(),
            companies::len(),
            uuids::len(),
            if registry.is_empty() { String::new() } else { format!(" ({registry})") },
            if stuck.is_empty() { String::new() } else { format!("; {}", stuck.join(", ")) },
            if unstick_note.is_empty() { String::new() } else { format!("; {unstick_note}") },
        );
        let due = said.as_ref().is_none_or(|(d, at)| *d != detail || at.elapsed() >= RESTATE);
        if due {
            let report = if snap.is_some() {
                apkaudio_contracts::agent_state::AgentReport::listening(self_test::MODULE, &detail)
            } else {
                apkaudio_contracts::agent_state::AgentReport::partial(self_test::MODULE, &detail)
            };
            match report.and_then(|r| r.on(controllers.iter().map(|c| c.adapter.clone())).publications()) {
                Ok(entries) => {
                    for (topic, payload, retain) in &entries {
                        apk_plugin_runner::loopback::published(client.publish(topic.clone(), QoS::AtLeastOnce, *retain, payload.clone()).is_ok());
                    }
                    *lock(&agent_state) = entries;
                }
                Err(e) => apk_plugin_runner::elog!(warn, "⚠️  [bluetooth] agent state not publishable: {e:?}"),
            }
            said = Some((detail, Instant::now()));
        }

        apk_plugin_runner::tick();
        std::thread::sleep(settings.scan_interval);
    }
}
