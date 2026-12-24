//! The native delegate can run before GPUI creates its first window, or
//! inside another window update. Only enqueue here. The receiver owns wakeup.
use std::{
    cell::RefCell,
    collections::VecDeque,
    future::poll_fn,
    path::PathBuf,
    rc::Rc,
    task::{Poll, Waker},
};

#[derive(Default)]
pub struct OpenEvents(Rc<RefCell<Inbox>>);

#[derive(Default)]
struct Inbox {
    paths: VecDeque<PathBuf>,
    refused: bool,
    waiter: Option<Waker>,
}

impl OpenEvents {
    pub(super) fn register(&self, app: &gpui::Application) {
        let inbox = Rc::downgrade(&self.0);
        app.on_open_urls(move |urls| {
            if let Some(inbox) = inbox.upgrade() {
                let waiter = inbox.borrow_mut().push(urls);
                if let Some(waiter) = waiter {
                    waiter.wake();
                }
            }
        });
    }

    pub fn first(&mut self) -> Option<PathBuf> {
        self.0.borrow_mut().paths.pop_front()
    }

    pub async fn receive(&mut self) -> (VecDeque<PathBuf>, bool) {
        poll_fn(|cx| {
            let mut inbox = self.0.borrow_mut();
            if inbox.paths.is_empty() && !inbox.refused {
                inbox.waiter = Some(cx.waker().clone());
                Poll::Pending
            } else {
                Poll::Ready((
                    std::mem::take(&mut inbox.paths),
                    std::mem::take(&mut inbox.refused),
                ))
            }
        })
        .await
    }
}

impl Inbox {
    fn push(&mut self, urls: Vec<String>) -> Option<Waker> {
        for url in urls {
            if self.paths.len() >= 1024 {
                self.refused = true;
                break;
            }
            if let Some(path) = local_path(&url) {
                self.paths.push_back(path);
            } else {
                self.refused = true;
            }
        }
        self.waiter.take()
    }
}

fn local_path(raw: &str) -> Option<PathBuf> {
    // WHATWG parsing repairs malformed input and resolves dot segments.
    // Reject those spellings before parsing so they cannot name another file.
    let (scheme, rest) = raw.split_once(':')?;
    let path = rest.strip_prefix("//").unwrap_or(rest);
    if !scheme.eq_ignore_ascii_case("file")
        || !path.starts_with('/')
        || path.starts_with("//")
        || path.ends_with('/')
        || (cfg!(windows) && !path[1..].contains('/'))
        || raw.contains(['\\', '?', '#', '|'])
        || raw.bytes().any(|b| b <= b' ' || b == 127)
        || path.split('/').any(|s| {
            matches!(
                s.replace("%2e", ".").replace("%2E", ".").as_str(),
                "." | ".."
            )
        })
    {
        return None;
    }
    for (i, _) in path.match_indices('%') {
        let byte = u8::from_str_radix(path.get(i + 1..i + 3)?, 16).ok()?;
        if matches!(byte, 0 | b'/')
            || (cfg!(windows) && byte == b'\\')
            || path.as_bytes()[i + 1] == b'+'
        {
            return None;
        }
    }
    let url = url::Url::parse(raw).ok()?;
    let file = url.to_file_path().ok()?;
    (file.is_absolute() && file.file_name().is_some()).then_some(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_refuses_remote_or_ambiguous_urls() {
        #[cfg(windows)]
        assert_eq!(local_path("file:///C:"), None);
        for raw in [
            "https://example.org/a",
            "file://host/a",
            "file://localhost/a",
            "file:relative",
            "file:////server/a",
            "file:///C|/x",
            "file:///a/",
            "file:///a%00",
            "file:///a%",
            "file:///a%0x",
            "file:///a%+1",
            "file:///a%2fb",
            "file:///a?b",
            "file:///a#b",
            "file:///a/../b",
            "file:///a/%2E./b",
            "file:///a\nb",
            "file:///",
        ] {
            assert_eq!(local_path(raw), None, "{raw}");
        }
    }

    #[test]
    fn launch_events_keep_order_and_decode_once() {
        let mut events = OpenEvents::default();
        let base = if cfg!(windows) {
            "file:///C:/"
        } else {
            "file:///"
        };
        let names = ["Blå % 日本", "%20", "a\u{30a}"];
        let paths = names.map(|name| {
            if cfg!(windows) {
                PathBuf::from("C:/")
            } else {
                PathBuf::from("/")
            }
            .join(name)
        });
        events.0.borrow_mut().push(vec![
            format!("{base}Bl%C3%A5%20%25%20%E6%97%A5%E6%9C%AC"),
            "https://example.org".into(),
            format!("{base}%2520"),
        ]);
        assert_eq!(events.first().as_ref(), Some(&paths[0]));
        events.0.borrow_mut().push(vec![format!("{base}a%CC%8A")]);
        let (batch, refused) = gpui::block_on(events.receive());
        assert!(refused);
        assert_eq!(batch, &paths[1..]);
    }
}
