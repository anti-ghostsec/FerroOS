//! Which programs the pop-ups in the corner are from, for their right-click
//! menu ("Turn off pop-ups from ..."). dunst shows them and doesn't say, so
//! the session bus is asked to repeat what's sent to it. Only the program's
//! name is kept, only in memory, and only while its pop-up is there: what a
//! notification says is dropped unread.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use ferro_bus::{call_daemon, connect, login, number, pad, put_text, read_start, text, Message};

const NAME: &str = "org.freedesktop.Notifications";
/// More pop-ups than there'd ever be: past it the oldest are forgotten.
const MOST: usize = 64;
/// As much of a message as holds the program's name.
const START: usize = 4096;

/// The pop-ups there are, by number, and whose each is.
#[derive(Default)]
struct Shown {
    /// Asked for, but dunst's number for them hasn't come yet.
    asked: Vec<(String, u32, String)>,
    from: BTreeMap<u32, String>,
}

impl Shown {
    fn hear(&mut self, m: &Message) {
        let first = || number(&m.body, 0, m.big_endian);
        match (m.kind, m.member.as_deref()) {
            (1, Some("Notify")) => {
                let (Some(who), Some((app, _))) = (&m.sender, text(&m.body, 0, m.big_endian)) else { return };
                if self.asked.len() >= MOST {
                    self.asked.remove(0);
                }
                self.asked.push((who.clone(), m.serial, app));
            }
            // dunst's answers: the pop-up's number, or an error.
            (2 | 3, _) => {
                let Some(at) = self.asked.iter().position(|(who, serial, _)| Some(who) == m.destination.as_ref() && Some(*serial) == m.reply_to)
                else {
                    return;
                };
                let (_, _, app) = self.asked.remove(at);
                if let Some(id) = first().filter(|&id| m.kind == 2 && id != 0) {
                    self.from.insert(id, app);
                    if self.from.len() > MOST {
                        self.from.pop_first();
                    }
                }
            }
            (4, Some("NotificationClosed")) => {
                first().map(|id| self.from.remove(&id));
            }
            // dunst ended, and its pop-ups with it.
            (4, Some("NameOwnerChanged")) => *self = Shown::default(),
            _ => {}
        }
    }
}

#[derive(Clone, Default)]
pub struct Popups(Arc<Mutex<Shown>>);

impl Popups {
    /// Listens until the session ends. Without a bus there's nothing to hear.
    pub fn start() -> Popups {
        let popups = Popups::default();
        let shown = popups.0.clone();
        std::thread::spawn(move || {
            let _ = listen(&shown);
            // Not told any more: what's known is out of date.
            *shown.lock().unwrap_or_else(|e| e.into_inner()) = Shown::default();
        });
        popups
    }

    /// The programs with a pop-up there now, each with its pop-ups' numbers.
    pub fn apps(&self) -> Vec<(String, Vec<u32>)> {
        let shown = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let mut apps: Vec<(String, Vec<u32>)> = Vec::new();
        for (id, app) in shown.from.iter().filter(|(_, a)| !a.trim().is_empty()) {
            match apps.iter_mut().find(|(a, _)| a == app) {
                Some((_, ids)) => ids.push(*id),
                None => apps.push((app.clone(), vec![*id])),
            }
        }
        apps
    }
}

fn listen(shown: &Mutex<Shown>) -> std::io::Result<()> {
    use std::io::Write;
    let mut bus = connect()?;
    login(&mut bus)?;
    bus.write_all(&call_daemon("org.freedesktop.DBus", "Hello", "", Vec::new()).bytes(1))?;
    let mut rules = Vec::new();
    for rule in [
        format!("type='method_call',interface='{NAME}',member='Notify'"),
        format!("type='method_return',sender='{NAME}'"),
        format!("type='error',sender='{NAME}'"),
        format!("type='signal',interface='{NAME}',member='NotificationClosed'"),
        format!("type='signal',sender='org.freedesktop.DBus',member='NameOwnerChanged',arg0='{NAME}'"),
    ] {
        put_text(&mut rules, &rule);
    }
    let mut ask = (rules.len() as u32).to_le_bytes().to_vec();
    ask.extend(rules);
    pad(&mut ask, 4);
    ask.extend(0u32.to_le_bytes());
    bus.write_all(&call_daemon("org.freedesktop.DBus.Monitoring", "BecomeMonitor", "asu", ask).bytes(2))?;
    loop {
        let m = read_start(&mut bus, START)?;
        shown.lock().unwrap_or_else(|e| e.into_inner()).hear(&m);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notify(who: &str, serial: u32, app: &str) -> Message {
        let mut body = Vec::new();
        put_text(&mut body, app);
        Message { kind: 1, member: Some("Notify".into()), sender: Some(who.into()), serial, body, ..Message::default() }
    }

    fn answer(who: &str, serial: u32, id: u32) -> Message {
        Message { kind: 2, destination: Some(who.into()), reply_to: Some(serial), body: id.to_le_bytes().to_vec(), ..Message::default() }
    }

    #[test]
    fn knows_whose_popups_are_there() {
        let p = Popups::default();
        let hear = |m: Message| p.0.lock().unwrap().hear(&m);
        hear(notify(":1.5", 7, "Mail"));
        assert!(p.apps().is_empty(), "not up yet");
        // The same serial from another program is another message.
        hear(notify(":1.6", 7, "Chat"));
        hear(answer(":1.6", 7, 2));
        hear(answer(":1.5", 7, 1));
        hear(notify(":1.5", 8, "Mail"));
        hear(answer(":1.5", 8, 3));
        hear(notify(":1.9", 1, " "));
        hear(answer(":1.9", 1, 4));
        assert_eq!(p.apps(), [("Mail".to_owned(), vec![1, 3]), ("Chat".to_owned(), vec![2])]);
        let closed = |id: u32| Message { kind: 4, member: Some("NotificationClosed".into()), body: id.to_le_bytes().to_vec(), ..Message::default() };
        hear(closed(2));
        hear(closed(1));
        assert_eq!(p.apps(), [("Mail".to_owned(), vec![3])]);
        hear(Message { kind: 4, member: Some("NameOwnerChanged".into()), ..Message::default() });
        assert!(p.apps().is_empty());
        for n in 0..500 {
            hear(notify(":1.5", n, "Mail"));
            hear(answer(":1.5", n, n + 1));
        }
        assert_eq!(p.0.lock().unwrap().from.len(), MOST);
    }
}
