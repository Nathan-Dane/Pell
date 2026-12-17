//! CLIPBOARD only. The owner serves bounded data until selection loss.
//! Even our own writes return through a separate requestor connection.
use super::{Error, MAX, Text};
use std::{
    thread,
    time::{Duration, Instant},
};
use x11rb::{
    CURRENT_TIME, NONE,
    connection::Connection,
    protocol::{Event, xproto::*},
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

x11rb::atom_manager! {
    Atoms: Cookies {
        CLIPBOARD, TARGETS, UTF8_STRING, PELL_TRANSFER,
        PLAIN: b"text/plain",
        UTF8: b"text/plain;charset=utf-8",
        UTF8_UPPER: b"text/plain;charset=UTF-8",
        TIMESTAMP, MULTIPLE, SAVE_TARGETS, TEXT, COMPOUND_TEXT,
    }
}

fn failed<E>(_: E) -> Error {
    Error::Failed
}

impl Atoms {
    fn text_target(&self, offered: &[Atom]) -> Result<Atom, Error> {
        // Permit selection metadata and alternate plain text encodings only.
        // Never interpret a rich object or file's fallback label as text.
        let text = [self.UTF8_STRING, self.UTF8, self.UTF8_UPPER, self.PLAIN];
        let aliases = [
            self.TARGETS,
            self.TIMESTAMP,
            self.MULTIPLE,
            self.SAVE_TARGETS,
            self.TEXT,
            self.COMPOUND_TEXT,
            AtomEnum::STRING.into(),
        ];
        if offered
            .iter()
            .any(|t| !text.contains(t) && !aliases.contains(t))
        {
            return Err(Error::Failed);
        }
        text.into_iter()
            .find(|t| offered.contains(t))
            .ok_or(Error::Failed)
    }
}

struct Client {
    conn: RustConnection,
    window: Window,
    atoms: Atoms,
}

impl Client {
    fn new() -> Result<Self, Error> {
        let (conn, screen) = RustConnection::connect(None).map_err(|_| Error::Unavailable)?;
        let root = conn.setup().roots[screen].root;
        let window = conn.generate_id().map_err(failed)?;
        conn.create_window(
            0,
            window,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &CreateWindowAux::default(),
        )
        .map_err(failed)?
        .check()
        .map_err(failed)?;
        let atoms = Atoms::new(&conn).map_err(failed)?.reply().map_err(failed)?;
        Ok(Self {
            conn,
            window,
            atoms,
        })
    }

    fn owner(&self) -> Result<Window, Error> {
        Ok(self
            .conn
            .get_selection_owner(self.atoms.CLIPBOARD)
            .map_err(failed)?
            .reply()
            .map_err(failed)?
            .owner)
    }

    fn serve(self, value: Text) -> Result<(), Error> {
        let data = &value.data[..value.len as usize];
        let a = &self.atoms;
        let targets = [a.TARGETS, a.UTF8_STRING, a.UTF8, a.PLAIN];
        loop {
            let request = match self.conn.wait_for_event().map_err(failed)? {
                Event::SelectionClear(r)
                    if r.response_type == SELECTION_CLEAR_EVENT
                        && r.owner == self.window
                        && r.selection == a.CLIPBOARD =>
                {
                    return Ok(());
                }
                Event::SelectionRequest(r)
                    if r.response_type == SELECTION_REQUEST_EVENT
                        && r.owner == self.window
                        && r.selection == a.CLIPBOARD =>
                {
                    r
                }
                _ => continue,
            };
            let property = if request.property == NONE {
                request.target
            } else {
                request.property
            };
            let mut answer = SelectionNotifyEvent {
                response_type: SELECTION_NOTIFY_EVENT,
                sequence: 0,
                time: request.time,
                requestor: request.requestor,
                selection: request.selection,
                target: request.target,
                property: NONE,
            };
            if targets.contains(&request.target) {
                let sent = if request.target == a.TARGETS {
                    self.conn.change_property32(
                        PropMode::REPLACE,
                        request.requestor,
                        property,
                        AtomEnum::ATOM,
                        &targets,
                    )
                } else {
                    self.conn.change_property8(
                        PropMode::REPLACE,
                        request.requestor,
                        property,
                        request.target,
                        data,
                    )
                };
                if sent.map_err(failed)?.check().is_ok() {
                    answer.property = property;
                }
            }
            // A requestor may have closed while its request was being served.
            self.conn
                .send_event(false, request.requestor, EventMask::NO_EVENT, answer)
                .map_err(failed)?
                .ignore_error();
            self.conn.flush().map_err(failed)?;
        }
    }

    fn publish(self, value: Text) -> Result<Window, Error> {
        self.conn
            .set_selection_owner(self.window, self.atoms.CLIPBOARD, CURRENT_TIME)
            .map_err(failed)?
            .check()
            .map_err(failed)?;
        let id = self.window;
        if self.owner()? != id {
            return Err(Error::Failed);
        }
        thread::Builder::new()
            .name("pell-clipboard".into())
            .spawn(move || {
                let _ = self.serve(value);
            })
            .map_err(failed)?;
        Ok(id)
    }

    fn fetch(
        &self,
        target: Atom,
        words: u32,
        deadline: Instant,
    ) -> Result<GetPropertyReply, Error> {
        let a = &self.atoms;
        self.conn
            .convert_selection(
                self.window,
                a.CLIPBOARD,
                target,
                a.PELL_TRANSFER,
                CURRENT_TIME,
            )
            .map_err(failed)?
            .check()
            .map_err(failed)?;
        while Instant::now() < deadline {
            match self.conn.poll_for_event().map_err(failed)? {
                Some(Event::SelectionNotify(event))
                    if event.requestor == self.window
                        && event.selection == a.CLIPBOARD
                        && event.target == target =>
                {
                    if event.property != a.PELL_TRANSFER {
                        return Err(Error::Failed);
                    }
                    let reply = self
                        .conn
                        .get_property(true, self.window, a.PELL_TRANSFER, AtomEnum::ANY, 0, words)
                        .map_err(failed)?
                        .reply()
                        .map_err(failed)?;
                    if reply.bytes_after != 0 {
                        return Err(Error::TooLarge);
                    }
                    return Ok(reply);
                }
                None => thread::sleep(Duration::from_millis(3)),
                _ => {}
            }
        }
        Err(Error::Failed)
    }

    fn read(&self, owner: Window, limit: usize) -> Result<Text, Error> {
        if owner == NONE || self.owner()? != owner {
            return Err(Error::Failed);
        }
        let a = &self.atoms;
        let deadline = Instant::now() + Duration::from_secs(1);
        let formats = self.fetch(a.TARGETS, 128, deadline)?;
        if formats.type_ != AtomEnum::ATOM.into() {
            return Err(Error::Failed);
        }
        let offered: Vec<_> = formats.value32().ok_or(Error::Failed)?.collect();
        let target = a.text_target(&offered)?;
        if self.owner()? != owner {
            return Err(Error::Failed);
        }
        let reply = self.fetch(target, limit.div_ceil(4) as u32, deadline)?;
        // Reject incremental transfers and substitutions. Never concatenate chunks.
        if reply.type_ != target || reply.format != 8 || self.owner()? != owner {
            return Err(Error::Failed);
        }
        if reply.value.len() > limit {
            return Err(Error::TooLarge);
        }
        let len = reply.value.len();
        let mut result = Text {
            len: len as i32,
            data: [0; MAX],
        };
        result.data[..len].copy_from_slice(&reply.value);
        Ok(result)
    }
}

pub(super) fn native(window: isize, limit: usize, input: Text) -> Result<Text, Error> {
    let reader = Client::new()?;
    reader
        .conn
        .get_window_attributes(window as Window)
        .map_err(failed)?
        .reply()
        .map_err(|_| Error::Unavailable)?;
    let owner = if input.len == 0 {
        reader.owner()?
    } else {
        Client::new()?.publish(input)?
    };
    reader.read(owner, limit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exchange;
    use std::{
        io::Write,
        process::{Command, Stdio},
    };

    #[test]
    #[ignore = "requires an isolated Xvfb server and xclip"]
    fn isolated_x11_round_trip() {
        assert_eq!(std::env::var("PELL_ISOLATED_X11").as_deref(), Ok("1"));
        let client = Client::new().expect("display");
        let window = client.window as isize;
        let text = "a🌱e\u{301}\r\nø";
        assert_eq!(exchange(window, Some(text), MAX).as_deref(), Ok(text));
        let a = &client.atoms;
        for mime in ["image/gif", "image/svg+xml", "text/uri-list"] {
            let other = client
                .conn
                .intern_atom(false, mime.as_bytes())
                .expect("intern")
                .reply()
                .expect("atom")
                .atom;
            assert_eq!(
                a.text_target(&[a.TARGETS, a.UTF8_STRING, other]),
                Err(Error::Failed)
            );
        }
        let owner = client.owner().expect("owner");
        let fake = SelectionClearEvent {
            response_type: SELECTION_CLEAR_EVENT,
            sequence: 0,
            time: CURRENT_TIME,
            owner,
            selection: a.CLIPBOARD,
        };
        client
            .conn
            .send_event(false, owner, EventMask::NO_EVENT, fake)
            .expect("send")
            .check()
            .expect("delivery");
        assert_eq!(exchange(window, None, MAX).as_deref(), Ok(text));
        let out = Command::new("xclip")
            .args(["-selection", "clipboard", "-out", "-target", "UTF8_STRING"])
            .output()
            .expect("xclip read");
        assert!(out.status.success());
        assert_eq!(out.stdout, text.as_bytes());
        assert_eq!(exchange(window, None, text.len() - 1), Err(Error::TooLarge));
        for (target, bytes, expected) in [
            ("UTF8_STRING", b"from xclip".as_slice(), Ok("from xclip")),
            ("UTF8_STRING", &[b'x'; MAX + 1], Err(Error::TooLarge)),
            ("image/png", b"not text", Err(Error::Failed)),
        ] {
            let before = client.owner().expect("owner");
            let mut writer = Command::new("xclip")
                .args([
                    "-selection",
                    "clipboard",
                    "-in",
                    "-target",
                    target,
                    "-quiet",
                ])
                .stdin(Stdio::piped())
                .spawn()
                .expect("start independent writer");
            writer
                .stdin
                .take()
                .expect("pipe")
                .write_all(bytes)
                .expect("write");
            let until = Instant::now() + Duration::from_secs(2);
            while client.owner().expect("owner") == before && Instant::now() < until {
                thread::sleep(Duration::from_millis(10));
            }
            let result = exchange(window, None, MAX);
            let _ = writer.kill();
            let _ = writer.wait();
            assert_eq!(result, expected.map(str::to_owned));
        }
    }
}
