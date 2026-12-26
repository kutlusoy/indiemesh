//! Turns control channel answers into plain command line output.

use crate::text::Text;

/// Splits a note answer (`ok<TAB>key<TAB>name=value...`) into success and text.
pub fn render_note(text: &Text, answer: &str) -> (bool, String) {
    let mut fields = answer.trim_end_matches('\n').split('\t');
    let ok = fields.next() == Some("ok");
    let Some(key) = fields.next() else {
        return (ok, String::new());
    };
    let args: Vec<(&str, &str)> = fields.filter_map(|f| f.split_once('=')).collect();
    (ok, text.format(key, &args))
}

pub struct Summary {
    pub status: String,
    pub address: String,
    pub backup_due: bool,
    /// name, address, blocked, online
    pub contacts: Vec<(String, String, bool, bool, bool)>,
    /// address, unread messages
    pub unread: Vec<(String, usize)>,
}

pub fn parse_home(text: &Text, answer: &str) -> Option<Summary> {
    let mut lines = answer.lines();
    if lines.next()? != "ok" {
        return None;
    }
    let mut summary = Summary {
        status: String::new(),
        address: String::new(),
        backup_due: false,
        contacts: Vec::new(),
        unread: Vec::new(),
    };
    for line in lines {
        let f: Vec<&str> = line.split('\t').collect();
        match f.as_slice() {
            ["status", key] => summary.status = text.get(key).to_owned(),
            ["address", a] => summary.address = (*a).to_owned(),
            ["backup", b] => summary.backup_due = *b == "1",
            ["unread", address, count, ..] => {
                summary
                    .unread
                    .push(((*address).to_owned(), count.parse().ok()?));
            }
            ["contact", name, address, flags, ..] => {
                let flags: u8 = flags.parse().ok()?;
                summary.contacts.push((
                    (*name).to_owned(),
                    (*address).to_owned(),
                    flags & 1 != 0,
                    flags & 2 != 0,
                    flags & 4 != 0,
                ));
            }
            // Lines that this reader does not know (relay, bridge, offers, ...) are skipped, so
            // a newer daemon does not break an older command line.
            _ => {}
        }
    }
    Some(summary)
}

pub fn render_status(text: &Text, summary: &Summary) -> String {
    let mut out = format!(
        "{}\n{}: {}\n{}: {}\n",
        summary.status,
        text.get("simple.home.my_address"),
        summary.address,
        "Contacts",
        summary.contacts.len()
    );
    if summary.backup_due {
        out.push_str(text.get("simple.backup.body"));
        out.push('\n');
    }
    out
}

pub fn render_contacts(text: &Text, summary: &Summary) -> String {
    if summary.contacts.is_empty() {
        return format!("{}\n", text.get("simple.home.empty"));
    }
    let mut out = String::new();
    for (name, address, blocked, online, repair) in &summary.contacts {
        let state = if *blocked {
            text.get("simple.contact.blocked")
        } else if *repair {
            text.get("simple.contact.repair")
        } else if *online {
            text.get("simple.contact.online")
        } else {
            text.get("simple.contact.offline")
        };
        let news = summary
            .unread
            .iter()
            .find(|(a, _)| a == address)
            .map(|(_, n)| text.format("simple.chat.new", &[("count", &n.to_string())]));
        match news {
            Some(news) => out.push_str(&format!("{name}\t{address}\t{state}\t{news}\n")),
            None => out.push_str(&format!("{name}\t{address}\t{state}\n")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::Lang;

    #[test]
    fn notes_and_summaries_are_rendered_in_the_language() {
        let de = Text::new(Lang::De);
        assert_eq!(
            render_note(&de, "ok\tsimple.add.done\tname=Berit\n"),
            (true, "Berit wurde hinzugefügt.".to_owned())
        );
        assert!(!render_note(&de, "err\tsimple.error.full\n").0);
        let answer = "ok\nstatus\tsimple.status.nearby\naddress\tx.indie\nnick\tAli\nshort\tAli@abc12345.indie\nbackup\t1\nbridge\t0\nexpert\t0\nunread\ty.indie\t3\ncontact\tBerit\ty.indie\t2\ncontact\tTom\tz.indie\t1\n";
        let summary = parse_home(&de, answer).unwrap();
        assert_eq!(summary.contacts.len(), 2);
        let list = render_contacts(&de, &summary);
        assert!(list.contains("Berit\ty.indie\tOnline\t3 neu"));
        assert!(list.contains("Tom\tz.indie\tGesperrt"));
        assert!(render_status(&de, &summary).contains("Mit Nodes in der Nähe verbunden"));
        assert!(parse_home(&de, "err\tx\n").is_none());
        // What the daemon sends today: more lines and more fields than this reader knows.
        let newer = "ok\nstatus\tsimple.status.nearby\naddress\tx.indie\nrelay\t1\noffers\t2\nunread\ty.indie\t3\t1\ncontact\tBerit\ty.indie\t2\t40\nfuture\tx\n";
        assert_eq!(parse_home(&de, newer).unwrap().contacts.len(), 1);
        assert!(parse_home(&de, "ok\nunread\ty.indie\tmany\n").is_none());
    }
}
