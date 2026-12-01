//! The note before macOS asks whether capycal may read its Keychain entries
//! and the calendars of Calendar.app: why it asks, what capycal reads and
//! what it leaves alone. The backend then asks for all of it at once.

use crate::dialog::View;

pub fn view(accounts: &[String], calendars: bool) -> View {
    let line = |label: &str, text: &str| (label.to_string(), text.to_string());
    let mut lines = Vec::new();
    if !accounts.is_empty() {
        lines.push(line(
            "Keychain",
            "only the passwords Capycal saved, to sign in to your calendar servers; \
             every other item stays closed",
        ));
        lines.push(line(
            "Sends",
            "passwords to your calendar servers, never into logs or anywhere else",
        ));
    }
    if calendars {
        lines.push(line(
            "Calendars",
            "the events of the Calendar.app calendars your syncs read or write",
        ));
    }
    let heading = match (accounts.is_empty(), calendars) {
        (false, true) => "Capycal needs the Keychain and your calendars",
        (false, false) => "Capycal needs the Keychain",
        _ => "Capycal needs your calendars",
    };
    let mut asks = Vec::new();
    match accounts {
        [] => {}
        [account] => asks.push(format!("for the password of {account}")),
        _ => asks.push(format!(
            "once per account for its password ({})",
            accounts.join(", ")
        )),
    }
    if calendars {
        asks.push("for access to your calendars".to_string());
    }
    let always = if accounts.is_empty() {
        ""
    } else {
        " For the passwords, choose Always Allow, so it does not ask again."
    };
    View {
        heading: heading.to_string(),
        message: format!(
            "{}macOS asks next whether Capycal may use them: now, one question after \
             the other, so nothing asks later on.",
            if accounts.is_empty() {
                ""
            } else {
                "This version of Capycal is new to the Keychain. "
            }
        ),
        lines,
        buttons: &["Continue"],
        links: Vec::new(),
        busy: false,
        destructive: false,
        progress: None,
        choice: None,
        warning: None,
        entry: None,
        secret: false,
        last_disabled: false,
        token: None,
        footnote: Some(format!("macOS asks {}.{always}", asks.join(" and "))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_names_the_accounts_macos_asks_about() {
        let one = view(&["work".to_string()], false);
        assert_eq!(one.heading, "Capycal needs the Keychain");
        assert_eq!(
            one.footnote.as_deref(),
            Some(
                "macOS asks for the password of work. For the passwords, choose Always Allow, so it does not ask again."
            )
        );
        let two = view(&["home".to_string(), "work".to_string()], true);
        assert_eq!(two.heading, "Capycal needs the Keychain and your calendars");
        assert_eq!(
            two.footnote.as_deref(),
            Some(
                "macOS asks once per account for its password (home, work) and for access to your calendars. For the passwords, choose Always Allow, so it does not ask again."
            )
        );
        assert_eq!(two.buttons, &["Continue"]);
    }

    #[test]
    fn test_calendars_alone() {
        let view = view(&[], true);
        assert_eq!(view.heading, "Capycal needs your calendars");
        assert_eq!(view.lines.len(), 1);
        assert!(view.message.starts_with("macOS asks next"));
        assert_eq!(
            view.footnote.as_deref(),
            Some("macOS asks for access to your calendars.")
        );
    }
}
