use crate::core::notify::NoticeStatus;
use crate::utils::help;
use anyhow::Result;
use clash_verge_draft::DraftTransaction;
use clash_verge_logging::{Type, logging, logging_error};
use clash_verge_task::scheduled_task::{self, CoalescingJob};
use serde::{Deserialize, Serialize};
use serde_yaml_ng::{Mapping, Value};
use sha2::{Digest as _, Sha256};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{
    LazyLock,
    atomic::{AtomicBool, Ordering},
};
use tristr::alias::String;

use super::{Config, IVerge, PrfSelected};
use crate::{core::handle::Handle, process::AsyncHandler};

static PENDING_DNS_OVERRIDE_NOTICE: AtomicBool = AtomicBool::new(false);

pub(crate) fn take_dns_override_notice() -> bool {
    PENDING_DNS_OVERRIDE_NOTICE.swap(false, Ordering::Relaxed)
}

const GLOBAL_TUN_DNS_CONFIG: &str = "global-tun-dns.yaml";
const STRICT_DNS_RESOLVERS: [Ipv4Addr; 2] = [Ipv4Addr::new(9, 9, 9, 10), Ipv4Addr::new(149, 112, 112, 10)];

#[derive(Deserialize)]
struct GlobalTunDnsConfig {
    profile_uid: String,
    proxy: String,
    resolvers: Option<Vec<Ipv4Addr>>,
}

pub(crate) async fn apply_global_tun_dns(
    profile_uid: &str,
    selected: &[PrfSelected],
    config: &mut Mapping,
) -> Result<()> {
    if !uses_global_tun(config) {
        return Ok(());
    }
    let path = crate::utils::dirs::app_home_dir()?.join(GLOBAL_TUN_DNS_CONFIG);
    let policy = match tokio::fs::read_to_string(path).await {
        Ok(content) => match serde_yaml_ng::from_str::<GlobalTunDnsConfig>(&content) {
            Ok(policy) => Some(policy),
            Err(error) => {
                logging!(
                    warn,
                    Type::Config,
                    "Could not parse the Global + TUN DNS override: {error}"
                );
                None
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            logging!(
                warn,
                Type::Config,
                "Could not read the Global + TUN DNS override: {error}"
            );
            None
        }
    };
    apply_global_tun_dns_policy(profile_uid, selected, config, policy.as_ref());
    Ok(())
}

fn uses_global_tun(config: &Mapping) -> bool {
    config.get("mode").and_then(Value::as_str) == Some("global")
        && config
            .get("tun")
            .and_then(Value::as_mapping)
            .and_then(|tun| tun.get("enable"))
            .and_then(Value::as_bool)
            == Some(true)
}

fn dns_proxy_name(proxy: &Mapping) -> Option<&str> {
    let name = proxy.get("name")?.as_str()?;
    let kind = proxy.get("type")?.as_str()?;
    // DNS cannot bootstrap through a node that first needs to resolve its own server.
    proxy.get("server")?.as_str()?.parse::<IpAddr>().ok()?;
    if matches!(kind, "vless" | "vmess" | "trojan" | "ss" | "ssr")
        && proxy
            .get("dialer-proxy")
            .is_none_or(|value| value.is_null() || value.as_str() == Some(""))
        && !name.trim().is_empty()
        && !matches!(
            name,
            "DIRECT" | "REJECT" | "REJECT-DROP" | "PASS" | "COMPATIBLE" | "GLOBAL" | "RULES"
        )
        && !name
            .chars()
            .any(|ch| matches!(ch, '&' | '=' | '#' | '%') || ch.is_control())
    {
        Some(name)
    } else {
        None
    }
}

fn strict_dns_proxy<'a>(config: &'a Mapping, selected: &[PrfSelected], pinned: Option<&str>) -> &'a str {
    let mut names = config
        .get("proxies")
        .and_then(Value::as_sequence)
        .into_iter()
        .flatten()
        .filter_map(Value::as_mapping)
        .filter_map(dns_proxy_name);
    if let Some(name) = pinned {
        return names.find(|&candidate| candidate == name).unwrap_or("REJECT");
    }

    let choices: HashMap<&str, &str> = selected
        .iter()
        .filter_map(|item| Some((item.name.as_deref()?, item.now.as_deref()?)))
        .collect();
    let mut current = "GLOBAL";
    for _ in 0..choices.len() {
        let Some(&next) = choices.get(current) else { break };
        current = next;
    }
    names
        .clone()
        .find(|&name| name == current)
        .or_else(|| names.next())
        .unwrap_or("REJECT")
}

fn apply_global_tun_dns_policy(
    profile_uid: &str,
    selected: &[PrfSelected],
    config: &mut Mapping,
    policy: Option<&GlobalTunDnsConfig>,
) {
    if !uses_global_tun(config) {
        return;
    }
    let policy = policy.filter(|policy| policy.profile_uid == profile_uid);
    let proxy = strict_dns_proxy(config, selected, policy.map(|policy| policy.proxy.as_str()));
    let addresses = policy
        .and_then(|policy| policy.resolvers.as_deref())
        .filter(|addresses| !addresses.is_empty())
        .unwrap_or(&STRICT_DNS_RESOLVERS);
    let resolvers = Value::Sequence(
        addresses
            .iter()
            .map(|ip| Value::from(format!("https://{ip}/dns-query#{proxy}")))
            .collect(),
    );
    let mut dns = config
        .remove("dns")
        .and_then(|value| value.as_mapping().cloned())
        .unwrap_or_default();
    for field in ["default-nameserver", "nameserver", "proxy-server-nameserver"] {
        dns.insert(field.into(), resolvers.clone());
    }
    for field in ["fallback", "direct-nameserver"] {
        dns.insert(field.into(), Value::Sequence(Vec::new()));
    }
    for field in ["nameserver-policy", "proxy-server-nameserver-policy"] {
        dns.insert(field.into(), Value::Mapping(Mapping::new()));
    }
    dns.insert("enable".into(), true.into());
    dns.insert("respect-rules".into(), false.into());
    dns.insert("prefer-h3".into(), false.into());
    config.insert("dns".into(), dns.into());

    #[cfg(windows)]
    if let Some(Value::Mapping(tun)) = config.get_mut("tun") {
        // Windows needs strict routing to intercept DNS on other interfaces.
        tun.insert("auto-route".into(), true.into());
        tun.insert("strict-route".into(), true.into());
        tun.insert("dns-mode".into(), "hijack".into());
        tun.insert("dns-hijack".into(), ["any:53", "tcp://any:53"].as_slice().into());
    }
}

const PROVIDER_DNS_FIELDS: [&str; 3] = [
    "proxy-server-nameserver",
    "proxy-server-nameserver-policy",
    "nameserver-policy",
];

pub(crate) fn dns_override_source(profile_uid: &str, config: &Mapping) -> Result<Option<String>> {
    let Some(dns) = config.get("dns").and_then(Value::as_mapping) else {
        return Ok(None);
    };
    let fields: Mapping = PROVIDER_DNS_FIELDS
        .iter()
        .filter_map(|key| {
            let value = dns.get(*key)?;
            let nonempty = match value {
                Value::Sequence(values) => !values.is_empty(),
                Value::Mapping(values) => !values.is_empty(),
                Value::String(value) => !value.trim().is_empty(),
                _ => false,
            };
            nonempty.then(|| (Value::from(*key), value.clone()))
        })
        .collect();
    if fields.is_empty() {
        return Ok(None);
    }

    let mut canonical = serde_json::to_value(fields)?;
    canonical.sort_all_objects();
    let mut digest = Sha256::new();
    digest.update(profile_uid.as_bytes());
    digest.update([0]);
    digest.update(serde_json::to_vec(&canonical)?);
    Ok(Some(help::hex_encode(&digest.finalize()).into()))
}

#[derive(Debug, Clone)]
pub(crate) struct DnsOverrideState {
    profile_uid: String,
    pub source: Option<String>,
    pub enabled: bool,
    requested: bool,
    confirmation: Option<String>,
}

impl DnsOverrideState {
    pub fn new(profile_uid: &str, source: Option<String>, requested: bool, confirmation: Option<String>) -> Self {
        let enabled = requested && (source.is_none() || source == confirmation);
        Self {
            profile_uid: profile_uid.into(),
            source,
            enabled,
            requested,
            confirmation,
        }
    }

    fn apply_to(&self, verge: &mut IVerge) -> bool {
        if self.profile_uid.is_empty() {
            return false;
        }
        let settings = verge.dns_settings_for(&self.profile_uid);
        // A later settings write must not be overwritten by an earlier runtime generation.
        if (settings.enabled, settings.confirmation.as_ref()) != (self.requested, self.confirmation.as_ref()) {
            return false;
        }
        let clear_confirmation = self.confirmation.is_some() && self.source != self.confirmation;
        if self.enabled == self.requested
            && !clear_confirmation
            && verge.profile_dns_settings.contains_key(&self.profile_uid)
        {
            return false;
        }
        verge.profile_dns_settings.insert(
            self.profile_uid.clone(),
            ProfileDnsSettings {
                enabled: self.enabled,
                confirmation: if clear_confirmation {
                    None
                } else {
                    self.confirmation.clone()
                },
            },
        );
        true
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, specta::Type)]
pub struct ProfileDnsSettings {
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmation: Option<String>,
}

impl IVerge {
    pub(crate) fn dns_settings_for(&self, profile_uid: &str) -> ProfileDnsSettings {
        self.profile_dns_settings
            .get(profile_uid)
            .cloned()
            .unwrap_or(ProfileDnsSettings {
                enabled: self.enable_dns_settings.unwrap_or(false),
                confirmation: None,
            })
    }
}

static DNS_OVERRIDE_SYNC: LazyLock<CoalescingJob> = LazyLock::new(|| {
    AsyncHandler::start_driver(scheduled_task::coalescing(
        || async { logging_error!(Type::Config, Config::sync_dns_override().await) },
        || logging!(error, Type::Config, "DNS override synchronization panicked"),
    ))
});

impl Config {
    pub(crate) fn request_dns_override_sync() {
        DNS_OVERRIDE_SYNC.request();
    }

    pub(crate) async fn sync_dns_override() -> Result<()> {
        let _config_write = Self::lock_config_write().await;
        let state = Self::runtime().await.data_arc().dns_override.clone();
        let Some(state) = state else {
            return Ok(());
        };
        let verge = Self::verge().await;
        let transaction = DraftTransaction::begin(vec![&verge])?;
        if !verge.edit_draft(|draft| state.apply_to(draft)) {
            return Ok(());
        }
        // The runtime is already committed; a disk failure cannot undo its effective settings.
        transaction.commit();
        if state.requested && !state.enabled {
            PENDING_DNS_OVERRIDE_NOTICE.store(true, Ordering::Relaxed);
            Handle::notice(NoticeStatus::DnsOverrideAutoDisabled, "");
        }
        let result = verge.data_arc().save_file().await;
        Handle::refresh_verge();
        result
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, reason = "tests assert by panicking")]
mod tests {
    use super::{
        DnsOverrideState, GlobalTunDnsConfig, ProfileDnsSettings, apply_global_tun_dns_policy, dns_override_source,
    };
    use crate::config::{IVerge, PrfSelected};
    use anyhow::Result;
    use serde_yaml_ng::Mapping;

    fn mapping(yaml: &str) -> Mapping {
        serde_yaml_ng::from_str(yaml).expect("valid fixture")
    }

    #[test]
    fn global_tun_dns_defaults_to_strict_dns_on_a_fresh_install() {
        for (mode, tun) in [
            ("rule", true),
            ("direct", true),
            ("global", false),
            ("rule", false),
            ("global", true),
        ] {
            let mut current = mapping(&format!(
                "mode: {mode}\ntun: {{enable: {tun}, dns-mode: disabled}}\n\
                 dns: {{nameserver: [system, 223.6.6.6], ipv6: false}}\n\
                 proxies: [{{name: Tokyo, type: vless, server: 192.0.2.2}}]"
            ));
            let previous = current.clone();
            apply_global_tun_dns_policy("home", &[], &mut current, None);
            if (mode, tun) == ("global", true) {
                let dns = current["dns"].as_mapping().expect("DNS mapping");
                let servers =
                    mapping("list: ['https://9.9.9.10/dns-query#Tokyo', 'https://149.112.112.10/dns-query#Tokyo']");
                assert_eq!(dns["nameserver"], servers["list"]);
                assert_eq!(dns["default-nameserver"], servers["list"]);
                assert_eq!(dns["ipv6"], previous["dns"]["ipv6"]);
                #[cfg(windows)]
                {
                    let expected = mapping(
                        "tun: {enable: true, auto-route: true, strict-route: true, dns-mode: hijack, dns-hijack: ['any:53', 'tcp://any:53']}",
                    );
                    assert_eq!(current["tun"], expected["tun"]);
                }
            } else {
                assert_eq!(current, previous);
            }
        }
    }

    #[test]
    fn global_tun_dns_uses_the_profile_policy_or_the_recorded_global_exit() -> Result<()> {
        let policy: GlobalTunDnsConfig =
            serde_yaml_ng::from_str("profile_uid: home\nproxy: Tokyo\nresolvers: [1.1.1.1]")?;
        let selected: Vec<PrfSelected> =
            serde_yaml_ng::from_str("[{name: GLOBAL, now: Nodes}, {name: Nodes, now: Osaka}]")?;
        let mut config = mapping(
            "mode: global\ntun: {enable: true}\n\
             dns: {fallback: [system], direct-nameserver: [223.6.6.6], nameserver-policy: {'+.example': system}}\n\
             proxies: [{name: Tokyo, type: vless, server: 192.0.2.3}, {name: Osaka, type: vless, server: 192.0.2.4}]",
        );
        apply_global_tun_dns_policy("home", &selected, &mut config, Some(&policy));
        assert_eq!(
            config["dns"]["nameserver"],
            mapping("list: ['https://1.1.1.1/dns-query#Tokyo']")["list"]
        );
        apply_global_tun_dns_policy("travel", &selected, &mut config, Some(&policy));
        let expected = mapping("list: ['https://9.9.9.10/dns-query#Osaka', 'https://149.112.112.10/dns-query#Osaka']");
        let dns = config["dns"].as_mapping().expect("DNS mapping");
        for field in ["nameserver", "default-nameserver", "proxy-server-nameserver"] {
            assert_eq!(dns[field], expected["list"]);
        }
        for field in ["fallback", "direct-nameserver"] {
            assert!(dns[field].as_sequence().is_some_and(Vec::is_empty));
        }
        assert!(dns["nameserver-policy"].as_mapping().is_some_and(Mapping::is_empty));
        Ok(())
    }

    #[test]
    fn global_tun_dns_fails_closed_without_a_proxy_that_can_bootstrap() -> Result<()> {
        let mut config = mapping(
            "mode: global\ntun: {enable: true}\ndns: {nameserver: [system]}\n\
             proxies: [{name: Hostname, type: vless, server: node.example}, {name: Direct, type: direct}]",
        );
        let selected = serde_yaml_ng::from_str::<Vec<PrfSelected>>("[{name: GLOBAL, now: DIRECT}]")?;
        apply_global_tun_dns_policy("home", &selected, &mut config, None);
        let expected =
            mapping("list: ['https://9.9.9.10/dns-query#REJECT', 'https://149.112.112.10/dns-query#REJECT']");
        assert_eq!(config["dns"]["nameserver"], expected["list"]);
        Ok(())
    }

    #[test]
    fn dns_override_detects_each_original_field_but_not_empty_placeholders() -> Result<()> {
        for field in [
            "proxy-server-nameserver: [https://doh.pub/dns-query]",
            "proxy-server-nameserver-policy: {'www.yournode.com': '114.114.114.114'}",
            "nameserver-policy: {'+.quandao.com': ['https://doh.dohcore.com:2096/dns-query/#skip-cert-verify=true']}",
        ] {
            assert!(dns_override_source("profile", &mapping(&format!("dns: {{{field}}}")))?.is_some());
            assert!(dns_override_source("profile", &mapping(field))?.is_none());
        }
        for yaml in [
            "{}",
            "dns: {nameserver: [1.1.1.1]}",
            "dns: {proxy-server-nameserver: [], proxy-server-nameserver-policy: null, nameserver-policy: {}}",
        ] {
            assert!(dns_override_source("profile", &mapping(yaml))?.is_none());
        }
        Ok(())
    }

    #[test]
    fn dns_override_confirmation_survives_formatting_but_not_a_different_source() -> Result<()> {
        let original = mapping("dns: {nameserver-policy: {a.example: 1.1.1.1, b.example: [8.8.8.8]}}");
        let source = dns_override_source("one", &original)?;
        let reordered =
            mapping("dns:\n  nameserver-policy:\n    b.example: [8.8.8.8]\n    a.example: 1.1.1.1\nport: 7890");
        assert_eq!(source, dns_override_source("one", &reordered)?);
        assert!(DnsOverrideState::new("one", source.clone(), true, source.clone()).enabled);
        assert!(!DnsOverrideState::new("two", dns_override_source("two", &original)?, true, source.clone()).enabled);
        let changed = mapping("dns: {nameserver-policy: {a.example: 9.9.9.9, b.example: [8.8.8.8]}}");
        assert!(!DnsOverrideState::new("one", dns_override_source("one", &changed)?, true, source).enabled);
        Ok(())
    }

    #[test]
    fn dns_override_confirmation_survives_restart_only_for_the_same_source() -> Result<()> {
        let source = Some("provider-dns".into());
        let confirmed = IVerge {
            profile_dns_settings: [(
                "one".into(),
                ProfileDnsSettings {
                    enabled: true,
                    confirmation: source.clone(),
                },
            )]
            .into(),
            ..IVerge::default()
        };
        let saved = serde_yaml_ng::to_string(&confirmed)?;
        let mut restarted: IVerge = serde_yaml_ng::from_str(&saved)?;
        let settings = restarted.dns_settings_for("one");
        let state = DnsOverrideState::new("one", source.clone(), settings.enabled, settings.confirmation);
        assert!(state.enabled);
        assert!(!state.apply_to(&mut restarted));
        for (saved, source) in [
            (saved, Some("updated".into())),
            (
                "enable_dns_settings: true\ndns_override_confirmation: provider-dns".to_owned(),
                source,
            ),
        ] {
            let mut restarted: IVerge = serde_yaml_ng::from_str(&saved)?;
            let settings = restarted.dns_settings_for("one");
            let state = DnsOverrideState::new("one", source, settings.enabled, settings.confirmation);
            assert!(!state.enabled, "a previous session must not bypass startup protection");
            assert!(state.apply_to(&mut restarted));
            assert!(!restarted.dns_settings_for("one").enabled);
        }
        Ok(())
    }

    #[test]
    fn dns_override_applies_only_to_current_preferences() {
        let mut verge = IVerge {
            enable_dns_settings: Some(true),
            ..IVerge::default()
        };
        let state = DnsOverrideState::new("one", Some("provider-dns".into()), true, None);
        assert!(state.apply_to(&mut verge));
        assert!(!verge.dns_settings_for("one").enabled);
        assert!(!state.apply_to(&mut verge));
        let disabled = DnsOverrideState::new("one", None, false, None);
        assert!(!disabled.apply_to(&mut verge));
        assert!(!disabled.enabled);

        verge.profile_dns_settings.insert(
            "one".into(),
            ProfileDnsSettings {
                enabled: true,
                confirmation: Some("provider-dns".into()),
            },
        );
        assert!(!state.apply_to(&mut verge));
        let settings = verge.dns_settings_for("one");
        assert!(settings.enabled);
        assert_eq!(settings.confirmation.as_deref(), Some("provider-dns"));
        let leaving = DnsOverrideState::new("one", None, true, settings.confirmation);
        assert!(leaving.apply_to(&mut verge));
        assert!(verge.dns_settings_for("one").confirmation.is_none());
    }

    #[test]
    fn automatic_disable_is_saved_only_for_the_affected_profile() -> Result<()> {
        let mut verge = IVerge {
            enable_dns_settings: Some(true),
            ..IVerge::default()
        };
        let first = DnsOverrideState::new("one", None, true, None);
        assert!(first.apply_to(&mut verge));
        let protected = DnsOverrideState::new("two", Some("provider-dns".into()), true, None);
        assert!(protected.apply_to(&mut verge));
        assert!(verge.dns_settings_for("one").enabled);
        assert!(!verge.dns_settings_for("two").enabled);
        assert!(verge.dns_settings_for("unvisited").enabled);
        assert_eq!(verge.enable_dns_settings, Some(true));
        let restarted: IVerge = serde_yaml_ng::from_str(&serde_yaml_ng::to_string(&verge)?)?;
        assert!(restarted.dns_settings_for("one").enabled);
        assert!(!restarted.dns_settings_for("two").enabled);
        Ok(())
    }

    #[test]
    fn switching_profiles_preserves_each_confirmation_until_its_source_changes() {
        let mut verge = IVerge::default();
        for uid in ["one", "two"] {
            verge.profile_dns_settings.insert(
                uid.into(),
                ProfileDnsSettings {
                    enabled: true,
                    confirmation: Some(uid.into()),
                },
            );
        }
        for uid in ["one", "two", "one"] {
            let settings = verge.dns_settings_for(uid);
            let state = DnsOverrideState::new(uid, Some(uid.into()), settings.enabled, settings.confirmation);
            assert!(state.enabled);
            assert!(!state.apply_to(&mut verge));
        }
        let settings = verge.dns_settings_for("two");
        let updated = DnsOverrideState::new("two", Some("updated".into()), settings.enabled, settings.confirmation);
        assert!(updated.apply_to(&mut verge));
        assert!(!verge.dns_settings_for("two").enabled);
        assert!(verge.dns_settings_for("two").confirmation.is_none());
        assert!(verge.dns_settings_for("one").enabled);
        assert_eq!(verge.dns_settings_for("one").confirmation.as_deref(), Some("one"));
    }
}
