//! The calendar picker of the sync form: the calendars of each account, of
//! Calendar.app and the configured feeds, matched with the `[calendars]`
//! entries of the config.

use std::collections::HashMap;

use capycal::{CalendarConfig, CalendarInfo, Config, DiscoveredCalendar, Protocol, calendar_key};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Source,
    Target,
}

#[derive(Debug, Clone)]
pub enum Listing<T> {
    Loading,
    Loaded(Vec<T>),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerItem {
    /// The calendar's own name; the group says where it is.
    pub label: String,
    pub enabled: bool,
    pub hint: Option<&'static str>,
    pub selected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerGroup {
    /// The account: a configured one, or one of Calendar.app.
    pub title: String,
    /// Where the account is: "CalDAV", "JMAP" or "Calendar.app".
    pub tag: Option<&'static str>,
    pub items: Vec<PickerItem>,
    /// "Loading…" or why the calendars could not be listed.
    pub status: Option<String>,
}

impl PickerGroup {
    /// The tag to show after the title, unless the title says it already.
    pub fn shown_tag(&self) -> Option<String> {
        self.tag.filter(|t| *t != self.title).map(str::to_string)
    }
}

/// A picked calendar: an existing entry or a new one to add.
#[derive(Debug, Clone, PartialEq)]
pub struct CalendarChoice {
    pub key: String,
    pub calendar: CalendarConfig,
    pub new_entry: bool,
}

/// One item and what choosing it means.
struct Entry {
    label: String,
    /// The Calendar.app account (source) it belongs to.
    section: Option<String>,
    writable: bool,
    hint: Option<&'static str>,
    /// The configured entry it is.
    key: Option<String>,
    /// Key proposal and entry for a calendar not configured yet.
    proposal: (String, CalendarConfig),
}

/// The entries of a group: title, tag, status, entries.
type Group = (String, Option<&'static str>, Option<String>, Vec<Entry>);

pub struct CalendarPicker {
    accounts: Vec<(String, Protocol, Listing<DiscoveredCalendar>)>,
    calendar_app: Option<Listing<CalendarInfo>>,
    configured: HashMap<String, CalendarConfig>,
}

pub const CALENDAR_APP: &str = "Calendar.app";
pub const FEEDS: &str = "Feeds";
/// Calendar.app's calendars that belong to no account.
pub const ON_MY_MAC: &str = "On My Mac";

fn protocol_tag(protocol: Protocol) -> &'static str {
    match protocol {
        Protocol::Caldav => "CalDAV",
        Protocol::Jmap => "JMAP",
    }
}

/// Configured accounts with their protocol, by name.
fn accounts_of(config: &Config) -> Vec<(String, Protocol)> {
    let mut accounts: Vec<(String, Protocol)> = config
        .accounts
        .iter()
        .map(|(name, a)| (name.clone(), a.protocol))
        .collect();
    accounts.sort_by_key(|(n, _)| n.to_lowercase());
    accounts
}

pub const FEED_INVALID: &str = "Paste the address, starting with https:// or webcal://";

/// Whether `url` can be a feed's address.
pub fn feed_url_valid(url: &str) -> bool {
    reqwest::Url::parse(url.trim()).is_ok_and(|u| {
        matches!(u.scheme(), "http" | "https" | "webcal" | "webcals") && u.host_str().is_some()
    })
}

/// A key for a new feed: the name of its site, "google" for
/// calendar.google.com.
pub fn feed_key(url: &str) -> String {
    let host = reqwest::Url::parse(url.trim())
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_default();
    let labels: Vec<&str> = host.split('.').collect();
    match labels.len() {
        n if n >= 2 && labels[n - 2].chars().any(|c| c.is_alphabetic()) => {
            calendar_key(labels[n - 2])
        }
        _ => "feed".to_string(),
    }
}

fn same_url(a: &str, b: &str) -> bool {
    a.trim_end_matches('/') == b.trim_end_matches('/')
}

/// Whether the configured calendar is this one found on the server. A JMAP
/// calendar may be named by its id or its name.
fn is_listed(calendar: &CalendarConfig, found: &DiscoveredCalendar) -> bool {
    match (&calendar.jmap_calendar, &found.jmap_id) {
        (Some(have), Some(id)) => have == id || Some(have) == found.display_name.as_ref(),
        (None, None) => calendar
            .url
            .as_deref()
            .is_some_and(|u| same_url(u, &found.url)),
        _ => false,
    }
}

impl CalendarPicker {
    pub fn new(config: &Config, with_calendar_app: bool) -> Self {
        Self {
            accounts: accounts_of(config)
                .into_iter()
                .map(|(a, p)| (a, p, Listing::Loading))
                .collect(),
            calendar_app: with_calendar_app.then_some(Listing::Loading),
            configured: config.calendars.clone(),
        }
    }

    pub fn set_account_listing(&mut self, account: &str, listing: Listing<DiscoveredCalendar>) {
        if let Some((_, _, l)) = self.accounts.iter_mut().find(|(a, _, _)| a == account) {
            *l = listing;
        }
    }

    pub fn set_calendar_app_listing(&mut self, listing: Listing<CalendarInfo>) {
        if self.calendar_app.is_some() {
            self.calendar_app = Some(listing);
        }
    }

    /// Follow a changed config: listings of remaining accounts stay, new
    /// accounts start loading.
    pub fn rebase(&mut self, config: &Config) {
        let mut old = std::mem::take(&mut self.accounts);
        self.accounts = accounts_of(config)
            .into_iter()
            .map(
                |(a, p)| match old.iter().position(|(o, op, _)| *o == a && *op == p) {
                    Some(i) => old.swap_remove(i),
                    None => (a, p, Listing::Loading),
                },
            )
            .collect();
        self.configured = config.calendars.clone();
    }

    /// List every account and Calendar.app again; returns the accounts.
    pub fn refresh(&mut self) -> Vec<String> {
        for (_, _, listing) in &mut self.accounts {
            *listing = Listing::Loading;
        }
        if self.calendar_app.is_some() {
            self.calendar_app = Some(Listing::Loading);
        }
        self.accounts.iter().map(|(a, _, _)| a.clone()).collect()
    }

    pub fn has_calendar_app(&self) -> bool {
        self.calendar_app.is_some()
    }

    /// Accounts whose calendars are not listed yet.
    pub fn accounts_to_discover(&self) -> Vec<String> {
        self.accounts
            .iter()
            .filter(|(_, _, l)| matches!(l, Listing::Loading))
            .map(|(a, _, _)| a.clone())
            .collect()
    }

    pub fn groups(&self, role: Role, current: Option<&str>) -> Vec<PickerGroup> {
        self.entries()
            .into_iter()
            .map(|(title, tag, status, entries)| PickerGroup {
                title,
                tag,
                status,
                items: entries
                    .into_iter()
                    .map(|e| {
                        let read_only = role == Role::Target && !e.writable;
                        PickerItem {
                            selected: e.key.is_some() && e.key.as_deref() == current,
                            label: e.label,
                            enabled: !read_only,
                            hint: if read_only { Some("Read-only") } else { e.hint },
                        }
                    })
                    .collect(),
            })
            .collect()
    }

    pub fn choose(&self, group: usize, item: usize) -> CalendarChoice {
        let entry = self
            .entries()
            .into_iter()
            .nth(group)
            .and_then(|(_, _, _, entries)| entries.into_iter().nth(item))
            .expect("a shown item");
        match entry.key {
            Some(key) => CalendarChoice {
                calendar: self.configured[&key].clone(),
                key,
                new_entry: false,
            },
            None => {
                let (base, calendar) = entry.proposal;
                let key = (1..)
                    .map(|n| match n {
                        1 => base.clone(),
                        n => format!("{base}_{n}"),
                    })
                    .find(|k| !self.configured.contains_key(k))
                    .unwrap_or_default();
                CalendarChoice {
                    key,
                    calendar,
                    new_entry: true,
                }
            }
        }
    }

    fn status<T>(listing: &Listing<T>) -> Option<String> {
        match listing {
            Listing::Loading => Some("Loading…".to_string()),
            Listing::Failed(e) => Some(e.clone()),
            Listing::Loaded(_) => None,
        }
    }

    /// Configured entries matching `filter`, sorted by key, as items.
    fn known(
        &self,
        filter: impl Fn(&CalendarConfig) -> bool,
        hint: Option<&'static str>,
    ) -> Vec<Entry> {
        let mut keys: Vec<&String> = self
            .configured
            .iter()
            .filter(|(_, c)| filter(c))
            .map(|(k, _)| k)
            .collect();
        keys.sort_by_key(|k| k.to_lowercase());
        keys.into_iter()
            .map(|k| Entry {
                label: k.clone(),
                section: None,
                writable: true,
                hint,
                key: Some(k.clone()),
                proposal: (k.clone(), self.configured[k].clone()),
            })
            .collect()
    }

    /// Every account by name, configured ones and those of Calendar.app
    /// alike, then the feeds.
    fn entries(&self) -> Vec<Group> {
        let mut groups = Vec::new();
        for (account, protocol, listing) in &self.accounts {
            let of_account = |c: &CalendarConfig| c.account.as_deref() == Some(account.as_str());
            let entries = match listing {
                Listing::Loaded(found) => {
                    let mut entries: Vec<Entry> = found
                        .iter()
                        .map(|cal| {
                            let display = cal.display_name.clone().unwrap_or_else(|| {
                                cal.href
                                    .trim_end_matches('/')
                                    .rsplit('/')
                                    .next()
                                    .unwrap_or_default()
                                    .to_string()
                            });
                            let key = self
                                .configured
                                .iter()
                                .find(|(_, c)| of_account(c) && is_listed(c, cal))
                                .map(|(k, _)| k.clone());
                            Entry {
                                proposal: (
                                    calendar_key(&display),
                                    CalendarConfig {
                                        account: Some(account.clone()),
                                        url: cal.jmap_id.is_none().then(|| cal.url.clone()),
                                        eventkit_calendar: None,
                                        ics_url: None,
                                        jmap_calendar: cal.jmap_id.clone(),
                                        concurrency: capycal::DEFAULT_CONCURRENCY,
                                    },
                                ),
                                section: None,
                                label: display,
                                writable: cal.writable,
                                hint: None,
                                key,
                            }
                        })
                        .collect();
                    entries.sort_by_key(|e| e.label.to_lowercase());
                    let missing = self.known(
                        |c| of_account(c) && !found.iter().any(|f| is_listed(c, f)),
                        Some("Not found on the server"),
                    );
                    entries.extend(missing);
                    entries
                }
                _ => self.known(of_account, None),
            };
            groups.push((
                account.clone(),
                Some(protocol_tag(*protocol)),
                Self::status(listing),
                entries,
            ));
        }
        if let Some(listing) = &self.calendar_app {
            let entries = match listing {
                Listing::Loaded(found) => found
                    .iter()
                    .map(|cal| {
                        let account_title =
                            cal.source.as_ref().map(|s| format!("{s}/{}", cal.title));
                        let key = self
                            .configured
                            .iter()
                            .find(|(_, c)| {
                                c.eventkit_calendar.as_deref().is_some_and(|id| {
                                    id == cal.identifier
                                        || id == cal.title
                                        || Some(id) == account_title.as_deref()
                                })
                            })
                            .map(|(k, _)| k.clone());
                        let source = cal.source.as_deref().unwrap_or("local");
                        Entry {
                            label: cal.title.clone(),
                            section: cal.source.clone(),
                            writable: cal.writable,
                            hint: None,
                            key,
                            proposal: (
                                calendar_key(&format!("{source} {}", cal.title)),
                                CalendarConfig {
                                    account: None,
                                    url: None,
                                    eventkit_calendar: Some(cal.identifier.clone()),
                                    ics_url: None,
                                    jmap_calendar: None,
                                    concurrency: capycal::DEFAULT_CONCURRENCY,
                                },
                            ),
                        }
                    })
                    .collect::<Vec<_>>(),
                _ => self.known(|c| c.eventkit_calendar.is_some(), None),
            };
            // A group per account, as Calendar.app shows them
            let mut entries = entries;
            entries.sort_by_key(|e| e.label.to_lowercase());
            if let Listing::Loaded(_) = listing {
                let mut sections: Vec<Option<String>> =
                    entries.iter().map(|e| e.section.clone()).collect();
                sections.sort();
                sections.dedup();
                for section in sections {
                    let (of, rest) = entries.into_iter().partition(|e| e.section == section);
                    entries = rest;
                    let title = section.unwrap_or_else(|| ON_MY_MAC.to_string());
                    groups.push((title, Some(CALENDAR_APP), None, of));
                }
            }
            if let Listing::Loaded(found) = listing {
                // Matched like EventKitClient::find_calendar does
                let lists = |id: &str| {
                    found.iter().any(|cal| {
                        id == cal.identifier
                            || id == cal.title
                            || cal
                                .source
                                .as_ref()
                                .is_some_and(|s| id == format!("{s}/{}", cal.title))
                    })
                };
                entries.extend(self.known(
                    |c| c.eventkit_calendar.as_deref().is_some_and(|id| !lists(id)),
                    Some("Not found in Calendar.app"),
                ));
            }
            // While loading, or what Calendar.app no longer lists
            if !entries.is_empty() || !matches!(listing, Listing::Loaded(_)) {
                groups.push((
                    CALENDAR_APP.to_string(),
                    Some(CALENDAR_APP),
                    Self::status(listing),
                    entries,
                ));
            }
        }
        groups.sort_by_cached_key(|(title, tag, _, _)| (title.to_lowercase(), *tag));
        let mut feeds = self.known(|c| c.is_ics(), None);
        for feed in &mut feeds {
            feed.writable = false;
        }
        if !feeds.is_empty() {
            groups.push((FEEDS.to_string(), None, None, feeds));
        }
        groups
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use capycal::{CalendarInfo, Config, DiscoveredCalendar};

    fn config() -> Config {
        toml::from_str(
            "[accounts.work]\nurl = \"https://x/\"\nusername = \"u\"\npassword = \"p\"\n\
             [calendars.team]\naccount = \"work\"\nurl = \"https://x/team/\"\n",
        )
        .unwrap()
    }

    fn found(href: &str, name: &str, writable: bool) -> DiscoveredCalendar {
        DiscoveredCalendar {
            href: href.into(),
            url: format!("https://x{href}"),
            display_name: Some(name.into()),
            color: None,
            writable,
            jmap_id: None,
        }
    }

    #[test]
    fn test_jmap_calendars_are_chosen_by_id() {
        let config: Config = toml::from_str(
            "[accounts.mail]\nurl = \"https://x/\"\nusername = \"u\"\npassword = \"p\"\n\
             protocol = \"jmap\"\n\
             [calendars.known]\naccount = \"mail\"\njmap_calendar = \"Team\"\n\
             [calendars.gone]\naccount = \"mail\"\njmap_calendar = \"zz\"\n",
        )
        .unwrap();
        let mut picker = CalendarPicker::new(&config, false);
        let jmap = |id: &str, name: &str| DiscoveredCalendar {
            jmap_id: Some(id.into()),
            ..found(&format!("/{id}"), name, true)
        };
        picker.set_account_listing(
            "mail",
            Listing::Loaded(vec![jmap("a", "Team"), jmap("b", "Home")]),
        );
        let items = picker.groups(Role::Source, None).remove(0).items;
        let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(labels, ["Home", "Team", "gone"]);
        assert_eq!(items[2].hint, Some("Not found on the server"));

        let new = picker.choose(0, 0);
        assert!(new.new_entry);
        assert_eq!(new.calendar.jmap_calendar.as_deref(), Some("b"));
        assert_eq!(new.calendar.url, None);
        // Configured by name, so no second entry for it
        let known = picker.choose(0, 1);
        assert_eq!((known.key.as_str(), known.new_entry), ("known", false));
    }

    #[test]
    fn test_known_calendars_show_while_loading_and_offline() {
        let mut picker = CalendarPicker::new(&config(), false);
        assert_eq!(picker.accounts_to_discover(), ["work"]);
        let groups = picker.groups(Role::Source, Some("team"));
        assert_eq!(groups[0].title, "work");
        assert_eq!(groups[0].status.as_deref(), Some("Loading…"));
        assert_eq!(groups[0].items[0].label, "team");
        assert!(groups[0].items[0].selected);
        picker.set_account_listing("work", Listing::Failed("offline".into()));
        assert_eq!(
            picker.groups(Role::Source, None)[0].status.as_deref(),
            Some("offline")
        );
        assert_eq!(picker.groups(Role::Source, None)[0].items.len(), 1);
    }

    #[test]
    fn test_choosing_reuses_or_proposes_entries_and_greys_out_read_only_targets() {
        let mut picker = CalendarPicker::new(&config(), false);
        picker.set_account_listing(
            "work",
            Listing::Loaded(vec![
                found("/team/", "Team", true),
                found("/shared/", "Team", false),
            ]),
        );
        let groups = picker.groups(Role::Target, None);
        let labels: Vec<&str> = groups[0].items.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(labels, ["Team", "Team"]);
        assert!(groups[0].items[0].enabled);
        assert!(!groups[0].items[1].enabled);
        assert_eq!(groups[0].items[1].hint, Some("Read-only"));
        assert!(picker.groups(Role::Source, None)[0].items[1].enabled);

        let reused = picker.choose(0, 0);
        assert_eq!((reused.key.as_str(), reused.new_entry), ("team", false));
        let new = picker.choose(0, 1);
        assert_eq!((new.key.as_str(), new.new_entry), ("team_2", true));
        assert_eq!(new.calendar.account.as_deref(), Some("work"));
        assert_eq!(new.calendar.url.as_deref(), Some("https://x/shared/"));
    }

    #[test]
    fn test_calendar_app_selects_a_calendar_configured_by_name() {
        let mut cfg = config();
        cfg.calendars.insert(
            "family".into(),
            toml::from_str("eventkit_calendar = \"Family\"").unwrap(),
        );
        let mut picker = CalendarPicker::new(&cfg, true);
        picker.set_calendar_app_listing(Listing::Loaded(vec![CalendarInfo {
            title: "Family".into(),
            source: Some("iCloud".into()),
            identifier: "ID-1".into(),
            writable: true,
        }]));
        let groups = picker.groups(Role::Target, Some("family"));
        let shown: Vec<(&str, &str, bool)> = groups
            .iter()
            .filter(|g| g.tag == Some(CALENDAR_APP))
            .flat_map(|g| {
                g.items
                    .iter()
                    .map(|i| (g.title.as_str(), i.label.as_str(), i.selected))
            })
            .collect();
        assert_eq!(shown, [("iCloud", "Family", true)]);
    }

    #[test]
    fn test_calendar_app_group() {
        let mut picker = CalendarPicker::new(&config(), true);
        picker.set_calendar_app_listing(Listing::Loaded(vec![CalendarInfo {
            title: "Family".into(),
            source: Some("iCloud".into()),
            identifier: "ID-1".into(),
            writable: true,
        }]));
        let groups = picker.groups(Role::Target, None);
        assert_eq!(
            (groups[0].title.as_str(), groups[0].tag),
            ("iCloud", Some(CALENDAR_APP))
        );
        assert_eq!(groups[0].items[0].label, "Family");
        let choice = picker.choose(0, 0);
        assert_eq!(choice.key, "icloud_family");
        assert_eq!(choice.calendar.eventkit_calendar.as_deref(), Some("ID-1"));
    }

    #[test]
    fn test_calendar_app_marks_a_configured_calendar_it_does_not_list() {
        let mut cfg = config();
        for (key, id) in [
            ("gone", "OLD-ID"),
            ("by_id", "ID-1"),
            ("by_name", "Family"),
            ("by_account", "iCloud/Family"),
        ] {
            cfg.calendars.insert(
                key.into(),
                toml::from_str(&format!("eventkit_calendar = \"{id}\"")).unwrap(),
            );
        }
        let mut picker = CalendarPicker::new(&cfg, true);
        picker.set_calendar_app_listing(Listing::Loaded(vec![CalendarInfo {
            title: "Family".into(),
            source: Some("iCloud".into()),
            identifier: "ID-1".into(),
            writable: true,
        }]));
        let groups = picker.groups(Role::Target, Some("gone"));
        let items: Vec<(&str, &str, Option<&str>, bool)> = groups
            .iter()
            .filter(|g| g.tag == Some(CALENDAR_APP))
            .flat_map(|g| {
                g.items
                    .iter()
                    .map(|i| (g.title.as_str(), i.label.as_str(), i.hint, i.selected))
            })
            .collect();
        assert_eq!(
            items,
            [
                (
                    CALENDAR_APP,
                    "gone",
                    Some("Not found in Calendar.app"),
                    true
                ),
                ("iCloud", "Family", None, false),
            ]
        );
    }

    #[test]
    fn test_accounts_of_every_kind_by_name_with_their_tag() {
        let mut picker = CalendarPicker::new(&config(), true);
        let cal = |title: &str, source: Option<&str>| CalendarInfo {
            title: title.into(),
            source: source.map(str::to_string),
            identifier: format!("{source:?}-{title}"),
            writable: true,
        };
        picker.set_calendar_app_listing(Listing::Loaded(vec![
            cal("Work", Some("iCloud")),
            cal("Calendar", Some("Exchange")),
            cal("family", Some("iCloud")),
            cal("Local", None),
            cal("Team", Some("work")),
        ]));
        picker.set_account_listing(
            "work",
            Listing::Loaded(vec![found("/b/", "b", true), found("/A/", "A", true)]),
        );
        let groups = picker.groups(Role::Source, None);
        let shown: Vec<(&str, Option<&str>, Vec<&str>)> = groups
            .iter()
            .map(|g| {
                let items = g.items.iter().map(|i| i.label.as_str()).collect();
                (g.title.as_str(), g.tag, items)
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("Exchange", Some(CALENDAR_APP), vec!["Calendar"]),
                ("iCloud", Some(CALENDAR_APP), vec!["family", "Work"]),
                (ON_MY_MAC, Some(CALENDAR_APP), vec!["Local"]),
                // The same name in Calendar.app and here: the tag tells them apart
                ("work", Some("CalDAV"), vec!["A", "b", "team"]),
                ("work", Some(CALENDAR_APP), vec!["Team"]),
            ]
        );
        // Choosing follows the shown order
        assert_eq!(
            picker.choose(1, 1).calendar.eventkit_calendar.as_deref(),
            Some("Some(\"iCloud\")-Work")
        );
        assert_eq!(
            picker.choose(3, 0).calendar.url.as_deref(),
            Some("https://x/A/")
        );
    }

    #[test]
    fn test_feeds_are_sources_only() {
        let mut cfg = config();
        cfg.calendars.insert(
            "google".into(),
            toml::from_str("ics_url = \"https://calendar.google.com/basic.ics\"").unwrap(),
        );
        let picker = CalendarPicker::new(&cfg, false);
        let groups = picker.groups(Role::Source, Some("google"));
        assert_eq!(groups[1].title, FEEDS);
        assert_eq!(groups[1].items[0].label, "google");
        assert!(groups[1].items[0].enabled && groups[1].items[0].selected);
        let target = &picker.groups(Role::Target, None)[1].items[0];
        assert!(!target.enabled);
        assert_eq!(target.hint, Some("Read-only"));
        assert_eq!(picker.choose(1, 0).key, "google");
        // Not one of the account's calendars
        assert_eq!(groups[0].items.len(), 1);
    }

    #[test]
    fn test_feed_key_and_address() {
        assert_eq!(
            feed_key("https://calendar.google.com/calendar/ical/x/basic.ics"),
            "google"
        );
        assert_eq!(
            feed_key("webcal://p01-calendars.icloud.com/published/2/x"),
            "icloud"
        );
        assert_eq!(feed_key("https://127.0.0.1/x.ics"), "feed");
        assert_eq!(feed_key("not an address"), "feed");
        assert!(feed_url_valid(" webcal://example.com/a.ics "));
        assert!(feed_url_valid("https://example.com/a.ics"));
        assert!(!feed_url_valid("example.com/a.ics"));
        assert!(!feed_url_valid("ftp://example.com/a.ics"));
        assert!(!feed_url_valid(""));
    }

    #[test]
    fn test_rebase_keeps_listings_of_remaining_accounts() {
        let mut picker = CalendarPicker::new(&config(), false);
        picker.set_account_listing("work", Listing::Loaded(vec![found("/team/", "Team", true)]));
        let mut more = config();
        more.accounts
            .insert("home".into(), more.accounts["work"].clone());
        picker.rebase(&more);
        assert_eq!(picker.accounts_to_discover(), ["home"]);
        assert_eq!(picker.groups(Role::Source, None)[1].items[0].label, "Team");
    }
}
