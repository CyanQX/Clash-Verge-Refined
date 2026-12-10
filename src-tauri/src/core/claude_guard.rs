mod processes;

use crate::{
    config::{ClaudeGuardConfig, Config, IVerge},
    core::handle::Handle,
    process::AsyncHandler,
    utils::network::{NetworkManager, ProxyType},
};
use anyhow::Context as _;
use clash_verge_logging::{Type, logging};
use clash_verge_task::watch_task;
use futures::{StreamExt as _, stream};
use processes::ClaudeProcesses;
use std::{net::IpAddr, sync::LazyLock, time::Duration};
use tauri_plugin_clash_verge_sysinfo::local_settings;
use tokio::{
    sync::watch,
    time::{self, Instant, MissedTickBehavior},
};

const CHECK_INTERVAL: Duration = Duration::from_secs(2);
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const OUTAGE_CONFIRMATION: Duration = Duration::from_secs(10);
const PROCESS_SCAN_INTERVAL: Duration = Duration::from_secs(1);
const MODE_CHECK_TIMEOUT: Duration = Duration::from_secs(1);

#[derive(Clone, PartialEq, Eq)]
struct GuardBaseline {
    ip: IpAddr,
    time_zone: Option<String>,
}

static BASELINE: LazyLock<watch::Sender<Option<GuardBaseline>>> = LazyLock::new(|| {
    let (sender, receiver) = watch::channel(None);
    AsyncHandler::spawn(move || {
        watch_task::run(receiver, monitor, |_| {
            logging!(error, Type::Core, "Claude exit monitor panicked");
        })
    });
    sender
});

pub(crate) fn publish_settings(settings: &IVerge) {
    let expected = settings.claude_guard.as_ref().and_then(|guard| {
        guard.expected_ip.map(|ip| GuardBaseline {
            ip: ip.to_canonical(),
            time_zone: guard
                .expected_time_zone
                .as_ref()
                .map(ToString::to_string)
                .or_else(|| local_settings::read().time_zone),
        })
    });
    BASELINE.send_if_modified(|previous| {
        if *previous == expected {
            return false;
        }
        *previous = expected;
        true
    });
}

async fn global_tun_is_requested() -> bool {
    Config::verge().await.latest_arc().enable_tun_mode == Some(true)
        && Config::clash().await.latest_arc().get_mode().as_deref() == Some("global")
}

async fn global_tun_is_active() -> bool {
    if !global_tun_is_requested().await {
        return false;
    }
    let request = async {
        // Other /configs fields vary by Mihomo version.
        let config = Handle::mihomo()
            .load_ctx()
            .build_request(reqwest::Method::GET, "/configs")?
            .send()
            .await?
            .error_for_status()?
            .json::<serde_json::Value>()
            .await?;
        Ok::<_, anyhow::Error>(is_global_tun(&config))
    };
    matches!(time::timeout(MODE_CHECK_TIMEOUT, request).await, Ok(Ok(true)))
}

fn is_global_tun(config: &serde_json::Value) -> bool {
    config.get("mode").and_then(serde_json::Value::as_str) == Some("global")
        && config.pointer("/tun/enable").and_then(serde_json::Value::as_bool) == Some(true)
}

pub(crate) async fn require_global_tun() -> anyhow::Result<()> {
    anyhow::ensure!(
        global_tun_is_active().await,
        "{}",
        clash_verge_i18n::t!("claudeGuard.globalTunRequired")
    );
    Ok(())
}

pub(crate) async fn capture_baseline() -> anyhow::Result<ClaudeGuardConfig> {
    require_global_tun().await?;
    let ip = probe_ip(None, ProxyType::ActiveMixed)
        .await
        .context("Could not verify the current public IP")?;
    let time_zone = local_settings::read()
        .time_zone
        .context("Could not read the Windows time zone")?;
    Ok(ClaudeGuardConfig {
        expected_ip: Some(ip),
        expected_time_zone: Some(time_zone.into()),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExitObservation {
    Address(IpAddr),
    Unverified,
    NetworkUnavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExitStatus {
    Expected,
    Unverified,
    Changed,
    Unreachable,
}

impl ExitStatus {
    const fn requires_stop(self) -> bool {
        matches!(self, Self::Changed | Self::Unreachable)
    }
}

struct Protection {
    expected: GuardBaseline,
    status: ExitStatus,
    time_zone_changed: bool,
    first_failed_probe: Option<Instant>,
}

impl Protection {
    const fn new(expected: GuardBaseline) -> Self {
        Self {
            expected,
            status: ExitStatus::Expected,
            time_zone_changed: false,
            first_failed_probe: None,
        }
    }

    fn observe(&mut self, observed: ExitObservation, started: Instant, completed: Instant) -> ExitStatus {
        match observed {
            ExitObservation::Address(ip) => {
                self.first_failed_probe = None;
                self.status = if ip.to_canonical() == self.expected.ip {
                    ExitStatus::Expected
                } else {
                    ExitStatus::Changed
                };
            }
            ExitObservation::Unverified if !self.status.requires_stop() => {
                self.first_failed_probe = None;
                self.status = ExitStatus::Unverified;
            }
            ExitObservation::NetworkUnavailable if !self.status.requires_stop() => {
                let first_failure = *self.first_failed_probe.get_or_insert(started);
                if completed.duration_since(first_failure) >= OUTAGE_CONFIRMATION {
                    self.status = ExitStatus::Unreachable;
                }
            }
            _ => {}
        }
        self.status
    }

    fn observe_time_zone(&mut self, observed: Option<&str>) {
        if let (Some(expected), Some(observed)) = (self.expected.time_zone.as_deref(), observed) {
            self.time_zone_changed = !expected.eq_ignore_ascii_case(observed);
        }
    }

    fn must_stop(&self) -> bool {
        self.status.requires_stop() || self.time_zone_changed
    }

    fn pause(&mut self) {
        self.status = ExitStatus::Expected;
        self.time_zone_changed = false;
        self.first_failed_probe = None;
    }
}

async fn probe_ip(expected: Option<IpAddr>, proxy: ProxyType) -> Option<IpAddr> {
    // Compare the same address family even if the exit supports both IPv4 and IPv6.
    let urls = match expected {
        Some(IpAddr::V4(_)) => ["https://api-ipv4.ip.sb/ip", "https://api.ipify.org"],
        Some(IpAddr::V6(_)) => ["https://api-ipv6.ip.sb/ip", "https://api6.ipify.org"],
        None => ["https://api.ip.sb/ip", "https://api64.ipify.org"],
    };
    let network = NetworkManager::new();
    for url in urls {
        let response = network.get_bytes(url, proxy, Some(PROBE_TIMEOUT.as_secs()), 64);
        if let Ok(Ok(body)) = time::timeout(PROBE_TIMEOUT, response).await
            && let Ok(body) = std::str::from_utf8(&body)
            && let Ok(ip) = body.trim().parse::<IpAddr>()
        {
            return Some(ip.to_canonical());
        }
    }
    None
}

async fn probe_exit(expected: IpAddr) -> ExitObservation {
    let proxy = ProxyType::ActiveMixed;
    if let Some(ip) = probe_ip(Some(expected), proxy).await {
        return ExitObservation::Address(ip);
    }

    let (cloudflare, google) = tokio::join!(
        probe_connectivity("https://cp.cloudflare.com/generate_204", proxy),
        probe_connectivity("https://www.gstatic.com/generate_204", proxy),
    );
    if cloudflare || google {
        ExitObservation::Unverified
    } else {
        ExitObservation::NetworkUnavailable
    }
}

async fn probe_connectivity(url: &str, proxy: ProxyType) -> bool {
    let network = NetworkManager::new();
    let response = network.get(url, proxy, Some(PROBE_TIMEOUT.as_secs()), None, false);
    matches!(time::timeout(PROBE_TIMEOUT, response).await, Ok(Ok(_)))
}

async fn monitor(expected: GuardBaseline, mut updates: watch::Receiver<Option<GuardBaseline>>) {
    let mut checks = time::interval(CHECK_INTERVAL);
    checks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let expected_ip = expected.ip;
    let mut observed_ips = std::pin::pin!(stream::unfold(checks, |mut checks| async move {
        checks.tick().await;
        let started = Instant::now();
        let observed = if global_tun_is_active().await {
            Some(probe_exit(expected_ip).await)
        } else {
            None
        };
        Some(((started, observed), checks))
    }));
    let mut scans = time::interval(PROCESS_SCAN_INTERVAL);
    scans.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut protection = Protection::new(expected);
    let mut language = local_settings::read().language;
    let mut processes = None;
    let mut stop_pending = false;

    loop {
        tokio::select! {
            biased;
            _ = updates.changed() => return,
            Some((started, observed)) = observed_ips.next() => {
                let Some(observed) = observed else {
                    protection.pause();
                    stop_pending = false;
                    continue;
                };
                let previous = protection.status;
                let next = protection.observe(observed, started, Instant::now());
                if next != previous {
                    if next.requires_stop() {
                        logging!(warn, Type::Core, "Claude guard triggered: proxy exit is {next:?}");
                        stop_pending = true;
                        scans.reset_immediately();
                    } else if next == ExitStatus::Unverified {
                        logging!(info, Type::Core, "Claude guard could not verify the public IP; an outage was not confirmed");
                    }
                }
            }
            _ = scans.tick() => {
                if !global_tun_is_requested().await {
                    protection.pause();
                    stop_pending = false;
                    continue;
                }
                let local = local_settings::read();
                if let Some(current) = local.language && language.as_ref() != Some(&current) {
                    logging!(info, Type::Core, "Claude guard observed a Windows display language change");
                    language = Some(current);
                }
                let time_zone_changed = protection.time_zone_changed;
                protection.observe_time_zone(local.time_zone.as_deref());
                let current = updates.clone();
                let stop = stop_pending || protection.must_stop();
                let _config_write = if stop {
                    let Ok(config_write) = Config::try_lock_config_write() else { continue };
                    if !global_tun_is_active().await {
                        protection.pause();
                        stop_pending = false;
                        continue;
                    }
                    if protection.time_zone_changed && !time_zone_changed {
                        logging!(warn, Type::Core, "Claude guard triggered: the Windows time zone changed");
                    }
                    Some(config_write)
                } else {
                    None
                };
                let scan = AsyncHandler::spawn_blocking(move || {
                    let mut processes = match processes {
                        Some(processes) => processes,
                        None => ClaudeProcesses::new()?,
                    };
                    processes.update(stop, || matches!(current.has_changed(), Ok(false)));
                    Ok::<_, sysinfo::Error>(processes)
                });
                processes = match scan.await {
                    Ok(Ok(updated)) => {
                        stop_pending = false;
                        Some(updated)
                    },
                    Ok(Err(error)) => {
                        logging!(error, Type::Core, "Failed to initialize the Claude process scan: {error}");
                        None
                    }
                    Err(error) => {
                        logging!(error, Type::Core, "Failed to scan Claude processes: {error}");
                        None
                    }
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ExitObservation, ExitStatus, GuardBaseline, OUTAGE_CONFIRMATION, Protection, is_global_tun};
    use std::{net::IpAddr, time::Duration};
    use tokio::time::Instant;

    fn protection(ip: IpAddr) -> Protection {
        Protection::new(GuardBaseline {
            ip,
            time_zone: Some("Tokyo Standard Time".into()),
        })
    }

    #[test]
    fn claude_guard_requires_both_live_global_and_tun() {
        for (mode, enable, expected) in [
            ("global", true, true),
            ("rule", true, false),
            ("direct", true, false),
            ("global", false, false),
            ("rule", false, false),
        ] {
            let config = serde_json::json!({ "mode": mode, "tun": { "enable": enable }, "unrelated": null });
            assert_eq!(is_global_tun(&config), expected);
        }
        assert!(!is_global_tun(&serde_json::json!({ "mode": "global" })));
    }

    #[test]
    fn pausing_resets_the_outage_timer_without_replacing_the_baseline() {
        let ip = IpAddr::from([192, 0, 2, 1]);
        let mut protection = protection(ip);
        let start = Instant::now();
        let later = start + OUTAGE_CONFIRMATION;
        let offline = ExitObservation::NetworkUnavailable;
        protection.observe(offline, start, start);
        protection.observe_time_zone(Some("Pacific Standard Time"));
        protection.pause();
        assert!(!protection.must_stop());
        assert_eq!(protection.expected.ip, ip);
        assert_eq!(protection.observe(offline, later, later), ExitStatus::Expected);
    }

    #[test]
    fn a_confirmed_exit_change_triggers_immediately() {
        let expected = IpAddr::from([192, 0, 2, 1]);
        let changed = IpAddr::from([192, 0, 2, 2]);
        let mut protection = protection(expected);
        let now = Instant::now();

        assert_eq!(
            protection.observe(ExitObservation::Unverified, now, now),
            ExitStatus::Unverified
        );
        assert_eq!(
            protection.observe(ExitObservation::Address(changed), now, now),
            ExitStatus::Changed
        );
        assert!(protection.must_stop());
        assert_eq!(
            protection.observe(ExitObservation::Unverified, now, now),
            ExitStatus::Changed
        );
        assert_eq!(
            protection.observe(ExitObservation::Address(expected), now, now),
            ExitStatus::Expected
        );
    }

    #[test]
    fn recovery_to_the_pinned_ip_clears_the_failure_window() {
        let expected = IpAddr::from([192, 0, 2, 1]);
        let mut protection = protection(expected);
        let start = Instant::now();
        let time = |seconds| start + Duration::from_secs(seconds);
        let offline = ExitObservation::NetworkUnavailable;

        assert_eq!(protection.observe(offline, time(0), time(4)), ExitStatus::Expected);
        assert_eq!(
            protection.observe(ExitObservation::Address(expected), time(4), time(6)),
            ExitStatus::Expected
        );
        assert_eq!(protection.observe(offline, time(8), time(12)), ExitStatus::Expected);
        assert_eq!(protection.observe(offline, time(12), time(16)), ExitStatus::Expected);
    }

    #[test]
    fn only_sustained_network_failure_triggers_the_outage() {
        let expected = IpAddr::from([192, 0, 2, 1]);
        let mut protection = protection(expected);
        let start = Instant::now();
        let retry = start + Duration::from_secs(4);
        let threshold = start + OUTAGE_CONFIRMATION;
        let offline = ExitObservation::NetworkUnavailable;

        assert_eq!(protection.observe(offline, start, retry), ExitStatus::Expected);
        assert_eq!(
            protection.observe(offline, retry, threshold - Duration::from_millis(1)),
            ExitStatus::Expected
        );
        assert_eq!(
            protection.observe(offline, threshold, threshold),
            ExitStatus::Unreachable
        );
        assert_eq!(
            protection.observe(ExitObservation::Unverified, threshold, threshold),
            ExitStatus::Unreachable
        );
        assert_eq!(
            protection.observe(ExitObservation::Address(expected), threshold, threshold),
            ExitStatus::Expected
        );
    }

    #[test]
    fn reachable_connection_with_no_ip_result_does_not_stop_claude() {
        let mut protection = protection(IpAddr::from([192, 0, 2, 1]));
        let start = Instant::now();
        let time = |seconds| start + Duration::from_secs(seconds);
        let offline = ExitObservation::NetworkUnavailable;

        assert_eq!(protection.observe(offline, time(0), time(6)), ExitStatus::Expected);
        assert_eq!(
            protection.observe(ExitObservation::Unverified, time(6), time(12)),
            ExitStatus::Unverified
        );
        assert_eq!(
            protection.observe(ExitObservation::Unverified, time(60), time(66)),
            ExitStatus::Unverified
        );
        assert_eq!(protection.observe(offline, time(66), time(72)), ExitStatus::Unverified);
        assert!(!protection.must_stop());
        assert_eq!(protection.observe(offline, time(72), time(78)), ExitStatus::Unreachable);
    }

    #[test]
    fn a_time_zone_change_stops_claude_without_an_ip_failure() {
        let mut protection = protection(IpAddr::from([192, 0, 2, 1]));
        protection.observe_time_zone(None);
        assert!(!protection.must_stop());
        protection.observe_time_zone(Some("Pacific Standard Time"));
        assert!(protection.must_stop());
        protection.observe_time_zone(None);
        assert!(protection.must_stop());
        protection.observe_time_zone(Some("Tokyo Standard Time"));
        assert!(!protection.must_stop());
    }
}
